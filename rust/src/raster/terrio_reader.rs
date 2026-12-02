use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use terrio::formats::RasterDriver;
use terrio::{DataType, Gcp, LazyRaster, ResampledReadOptions, WindowSampling};

use super::gdal_metadata::{Supplemental, append_gcps, band_alias, read_tiff_world_file, set_item};
use super::{BandInfo, BandRole, Overview, RasterInfo, ReadRequest};
use super::{
    add_number, add_text, append_coordinates, dataset_metadata, declared_range, overview_text,
    section,
};

pub(super) struct TerrioReader {
    raster: LazyRaster,
}

pub(super) fn is_tiff(signature: &[u8]) -> bool {
    matches!(
        signature.get(..4),
        Some(b"II*\0" | b"MM\0*" | b"II+\0" | b"MM\0+")
    )
}

pub(super) fn appended(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

pub(super) fn envi_header(path: &Path) -> Option<PathBuf> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("img"))
    {
        return None;
    }
    [appended(path, ".hdr"), path.with_extension("hdr")]
        .into_iter()
        .find(|header| {
            let mut magic = [0; 4];
            File::open(header)
                .and_then(|mut f| f.read_exact(&mut magic))
                .is_ok()
                && &magic == b"ENVI"
        })
}

impl TerrioReader {
    pub(super) fn open_tiff(path: &Path, file_size: u64) -> Result<(RasterInfo, Self)> {
        let name = path.to_str().context("文件路径无法表示为 UTF-8")?;
        // For ordinary TIFF names terrio also discovers the dataset's .msk sidecar.
        // The TIFF-only path prevents another driver claiming a TIFF with an unusual suffix.
        let raster = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff"))
        {
            terrio::open_raster_lazy(name)?
        } else {
            LazyRaster::open_tiff(name)?.context("无有效 TIFF 图像目录")?
        };
        Self::open(path, file_size, raster, None)
    }

    pub(super) fn open_envi(
        path: &Path,
        header: &Path,
        file_size: u64,
    ) -> Result<(RasterInfo, Self)> {
        let name = path.to_str().context("文件路径无法表示为 UTF-8")?;
        let raster = terrio::open_raster_lazy(name)?;
        let header = std::fs::read_to_string(header).context("无法读取 ENVI 头文件")?;
        Self::open(path, file_size, raster, Some(parse_envi_header(&header)))
    }

    fn open(
        path: &Path,
        file_size: u64,
        raster: LazyRaster,
        envi: Option<Vec<(String, String)>>,
    ) -> Result<(RasterInfo, Self)> {
        let format = match (raster.driver(), envi.is_some()) {
            (RasterDriver::GTiff, false) => "GTiff / GeoTIFF",
            (RasterDriver::ENVI, true) => "ENVI / ENVI .hdr Labelled",
            _ => anyhow::bail!("文件头与可用的栅格驱动不匹配"),
        };
        ensure!(raster.is_lazy(), "当前栅格驱动无法按窗口打开文件");
        let size = (
            u32::try_from(raster.width())?,
            u32::try_from(raster.height())?,
        );
        let complex = raster.is_complex();
        let components = if complex { 2 } else { 1 };
        let band_count = raster.band_count() / components;
        let header = raster.header();
        let overviews = raster
            .overviews()
            .into_iter()
            .map(|(w, h)| {
                Ok(Overview {
                    width: u32::try_from(w)?,
                    height: u32::try_from(h)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut files = vec![path.display().to_string()];
        for file in raster.file_list()? {
            if !files.contains(&file) {
                files.push(file);
            }
        }
        let extra = Supplemental::load(path, envi.is_none());
        if let Some(pam_path) = &extra.pam_path {
            let file = pam_path.display().to_string();
            if !files.contains(&file) {
                files.push(file);
            }
        }
        let world = if envi.is_none() && extra.transform.is_none() && !raster.has_geo_transform() {
            read_tiff_world_file(path)
        } else {
            None
        };
        if let Some((world_path, _)) = &world {
            files.push(world_path.display().to_string());
        }
        let mut sections = dataset_metadata(format, size, band_count, file_size, files, &overviews);

        let get_envi = |name: &str| {
            envi.as_deref()
                .unwrap_or_default()
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let map_info = get_envi("map info");
        let transform = if envi.is_some() {
            map_info.and_then(envi_transform).or(extra.transform)
        } else {
            extra
                .transform
                .or_else(|| raster.has_geo_transform().then(|| raster.geo_transform()))
                .or_else(|| world.map(|(_, transform)| transform))
        };

        let crs = extra
            .srs
            .as_deref()
            .map(terrio::crs::SpatialRef::from_wkt)
            .unwrap_or_else(|| raster.crs());
        let canonical_wkt = crs.to_wkt();
        let wkt = extra
            .srs
            .as_deref()
            .or_else(|| get_envi("coordinate system string"))
            .or(canonical_wkt.as_deref());
        let mut spatial = Vec::new();
        if let Some(code) = crs.epsg {
            spatial.push(("EPSG".into(), code.to_string()));
        } else if let Some(code) = crs.esri {
            spatial.push(("ESRI".into(), code.to_string()));
        }
        add_text(&mut spatial, "WKT", wkt);
        add_text(&mut spatial, "PROJ", crs.proj4.as_deref());
        section(&mut sections, "坐标参考系", spatial);

        append_coordinates(&mut sections, transform, size);
        let mut gcps = if extra.gcps.is_empty() {
            header.gcps.clone()
        } else {
            extra.gcps.clone()
        };
        if gcps.is_empty()
            && transform.is_none()
            && let Some(points) = get_envi("geo points")
        {
            gcps = envi_gcps(points);
        }
        append_gcps(&mut sections, &gcps, extra.gcp_srs.as_deref().or(wkt));

        let mut dataset_items = raster.metadata();
        dataset_items.retain(|(name, _)| !name.starts_with("TERRIO#"));
        let default_tags = [
            "TIFFTAG_DOCUMENTNAME",
            "TIFFTAG_IMAGEDESCRIPTION",
            "TIFFTAG_SOFTWARE",
            "TIFFTAG_DATETIME",
            "TIFFTAG_ARTIST",
            "TIFFTAG_HOSTCOMPUTER",
            "TIFFTAG_COPYRIGHT",
            "TIFFTAG_XRESOLUTION",
            "TIFFTAG_YRESOLUTION",
            "TIFFTAG_RESOLUTIONUNIT",
            "TIFFTAG_MINSAMPLEVALUE",
            "TIFFTAG_MAXSAMPLEVALUE",
            "TIFFTAG_MAKE",
            "TIFFTAG_MODEL",
            "TIFFTAG_PAGENAME",
        ];
        for key in default_tags {
            if let Some(value) = raster.metadata_item(key, "")
                && !dataset_items
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(key))
            {
                dataset_items.push((key.into(), value));
            }
        }
        section(&mut sections, "元数据", dataset_items);
        let mut structure = metadata_items(
            &raster,
            "IMAGE_STRUCTURE",
            &["COMPRESSION", "INTERLEAVE", "LAYOUT", "SOURCE_COLOR_SPACE"],
        );
        if let Some(interleave) = get_envi("interleave") {
            structure.push(("INTERLEAVE".into(), interleave.to_ascii_uppercase()));
        }
        if let Some(order) =
            get_envi("byte order").and_then(|order| order.trim().parse::<u8>().ok())
        {
            let order = match order {
                0 => "Little endian",
                1 => "Big endian",
                _ => "Unknown",
            };
            structure.push(("BYTE_ORDER".into(), order.into()));
        }
        if raster.has_mask() {
            structure.push(("掩膜".into(), "数据集掩膜".into()));
        }
        section(&mut sections, "IMAGE_STRUCTURE", structure);
        if raster.rpc().ok().flatten().is_some() {
            section(
                &mut sections,
                "RPC",
                metadata_items(
                    &raster,
                    "RPC",
                    &[
                        "ERR_BIAS",
                        "ERR_RAND",
                        "LINE_OFF",
                        "SAMP_OFF",
                        "LAT_OFF",
                        "LONG_OFF",
                        "HEIGHT_OFF",
                        "LINE_SCALE",
                        "SAMP_SCALE",
                        "LAT_SCALE",
                        "LONG_SCALE",
                        "HEIGHT_SCALE",
                        "LINE_NUM_COEFF",
                        "LINE_DEN_COEFF",
                        "SAMP_NUM_COEFF",
                        "SAMP_DEN_COEFF",
                    ],
                ),
            );
        }
        section(
            &mut sections,
            "SUBDATASETS",
            raster
                .subdatasets()
                .into_iter()
                .map(|sub| (sub.name, sub.description))
                .collect(),
        );
        if let Some(geolocation) = &header.geolocation {
            section(&mut sections, "GEOLOCATION", geolocation.items());
        }
        let overview_sizes = overview_text(&overviews);
        let mut bands = Vec::with_capacity(band_count);
        let descriptions = get_envi("band names")
            .map(|names| names.split(',').map(str::trim).collect::<Vec<_>>())
            .unwrap_or_default();
        for index in 0..band_count {
            let component = index * components + 1;
            let properties = header.band_metadata.get(index);
            let pam = extra.bands.get(&index);
            let declared_type = raster.band_data_type(component);
            let data_type = format!(
                "{}{}",
                if complex { "C" } else { "" },
                terrio::info::gdal_type_name(declared_type)
            );
            let color = if let Some(color) = pam.and_then(|band| band.color.as_deref()) {
                color
            } else if raster.alpha_band() == Some(component) {
                "Alpha"
            } else {
                header.band_color_interp(index + 1)
            };
            let palette =
                (index == 0 && !header.color_table.is_empty()).then(|| header.color_table.clone());
            let role = if palette.is_some() {
                BandRole::Palette
            } else {
                BandRole::from_description(color)
            };
            let description = [
                pam.and_then(|p| p.description.as_deref()),
                properties.and_then(|p| p.description.as_deref()),
                descriptions.get(index).copied(),
            ]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|value| !value.is_empty());
            let name = extra
                .band_alias(index)
                .or_else(|| properties.and_then(|properties| band_alias(&properties.items)))
                .or(description)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("波段 {}", index + 1));
            let mut items = vec![
                ("数据类型".into(), data_type.clone()),
                ("颜色解释".into(), color.into()),
            ];
            add_text(&mut items, "描述", description);
            if let Some((w, h)) = raster.block_size() {
                items.push(("块尺寸".into(), format!("{w} × {h}")));
            }
            if !overviews.is_empty() {
                items.push(("金字塔".into(), overview_sizes.clone()));
            }
            if let Some(palette) = &palette {
                items.push(("色表条目".into(), palette.len().to_string()));
            }
            let nodata = raster.band_nodata(component).or(pam.and_then(|p| p.nodata));
            let nodata_text = get_envi("data ignore value")
                .or_else(|| pam.and_then(|p| p.nodata_text.as_deref()))
                .or(extra.tiff_nodata.as_deref());
            if nodata.is_some() && nodata_text.is_some_and(|value| !value.is_empty()) {
                add_text(&mut items, "NoData", nodata_text);
            } else {
                add_number(&mut items, "NoData", nodata);
            }
            add_number(
                &mut items,
                "比例",
                pam.and_then(|p| p.scale)
                    .or(properties.and_then(|p| p.scale)),
            );
            add_number(
                &mut items,
                "偏移",
                pam.and_then(|p| p.offset)
                    .or(properties.and_then(|p| p.offset)),
            );
            add_text(
                &mut items,
                "单位",
                pam.and_then(|p| p.unit.as_deref())
                    .or_else(|| properties.and_then(|p| p.unit.as_deref())),
            );
            let mut band_items = properties.map(|p| p.items.clone()).unwrap_or_default();
            for (key, value) in extra.band_items(index) {
                set_item(&mut band_items, key, value);
            }
            declared_range(&mut items, &band_items);
            items.append(&mut band_items);
            if let Some(bits) = raster.band_metadata_item(component, "NBITS", "IMAGE_STRUCTURE") {
                items.push(("NBITS".into(), bits));
            }
            if complex {
                items.push(("预览值".into(), "实部".into()));
            }
            section(&mut sections, format!("波段 {}", index + 1), items);
            bands.push(BandInfo {
                name,
                data_type,
                role,
                is_byte: declared_type == DataType::U8,
                palette,
            });
        }
        for (band, domain, items) in raster.metadata_domains() {
            let label =
                band.map_or_else(|| domain.clone(), |i| format!("波段 {} · {domain}", i + 1));
            section(&mut sections, label, items.clone());
        }
        if let Some(items) = envi {
            section(&mut sections, "ENVI", items);
        }
        extra.append_sections(&mut sections, band_count);

        let info = RasterInfo {
            path: path.to_path_buf(),
            format: format.into(),
            width: size.0,
            height: size.1,
            file_size,
            bands,
            overviews,
            metadata: sections,
        };
        Ok((info, Self { raster }))
    }

    pub(super) fn open_sidecar_overviews(info: &mut RasterInfo) -> Result<Option<Self>> {
        let path = appended(&info.path, ".ovr");
        if !path.is_file() {
            return Ok(None);
        }
        let path = path.to_str().context("金字塔路径无法表示为 UTF-8")?;
        let raster = LazyRaster::open_tiff(path)?.context(".ovr 文件不是有效的 TIFF 金字塔")?;
        let components = if raster.is_complex() { 2 } else { 1 };
        ensure!(
            raster.band_count() == components * info.bands.len(),
            ".ovr 波段数量与 IMG 不一致"
        );
        for (index, band) in info.bands.iter().enumerate() {
            let declared =
                terrio::info::gdal_type_name(raster.band_data_type(index * components + 1));
            let compatible = if components == 2 {
                band.data_type.strip_prefix('C') == Some(declared)
            } else {
                band.data_type == declared
            };
            ensure!(compatible, ".ovr 波段 {} 的类型与 IMG 不一致", index + 1);
        }
        let size = (info.width, info.height);
        let same_grid = |w: usize, h: usize| -> Result<Overview> {
            let (w, h) = (u32::try_from(w)?, u32::try_from(h)?);
            ensure!(
                (w, h) != size && common_overview_factor(size, (w, h)),
                ".ovr 尺寸 {w} × {h} 与 IMG 金字塔网格不匹配"
            );
            Ok(Overview {
                width: w,
                height: h,
            })
        };
        let mut levels = vec![same_grid(raster.width(), raster.height())?];
        for (width, height) in raster.overviews() {
            levels.push(same_grid(width, height)?);
        }
        levels.sort_unstable_by(|left, right| {
            (right.width, right.height).cmp(&(left.width, left.height))
        });
        levels.dedup();
        let files = raster.file_list()?;
        let summary = overview_text(&levels);
        for metadata in &mut info.metadata {
            if metadata.name == "数据集"
                || metadata.name.starts_with("波段 ") && !metadata.name.contains(" · ")
            {
                set_item(&mut metadata.items, "金字塔", &summary);
            }
            if metadata.name == "文件列表" {
                for file in &files {
                    if !metadata.items.iter().any(|(_, existing)| existing == file) {
                        metadata
                            .items
                            .push(((metadata.items.len() + 1).to_string(), file.clone()));
                    }
                }
            }
        }
        info.overviews = levels;
        Ok(Some(Self { raster }))
    }

    pub(super) fn can_resample_overview(&self, full: (u32, u32), request: &ReadRequest) -> bool {
        let desired = (f64::from(request.window.width) / f64::from(request.width))
            .min(f64::from(request.window.height) / f64::from(request.height));
        let reduction = (f64::from(full.0) / self.raster.width() as f64)
            .min(f64::from(full.1) / self.raster.height() as f64);
        desired > 1.0 && reduction < desired * 1.2 + 0.1
    }

    pub(super) fn read_overview(
        &mut self,
        full: (u32, u32),
        request: &ReadRequest,
        count: usize,
    ) -> Result<Vec<Vec<f64>>> {
        let mut options = self.options(request);
        let x_ratio = self.raster.width() as f64 / f64::from(full.0);
        let y_ratio = self.raster.height() as f64 / f64::from(full.1);
        let w = request.window;
        options.window = Some((
            f64::from(w.x) * x_ratio,
            f64::from(w.y) * y_ratio,
            f64::from(w.width) * x_ratio,
            f64::from(w.height) * y_ratio,
        ));
        self.read_resampled(&options, WindowSampling::Fractional, count)
    }

    pub(super) fn nodata(&self, band: usize) -> Option<f64> {
        let component = band * if self.raster.is_complex() { 2 } else { 1 } + 1;
        let nodata = self.raster.band_nodata(component)?;
        if matches!(
            self.raster.band_data_type(component),
            DataType::U64 | DataType::I64
        ) && nodata.abs() >= 9_007_199_254_740_992.0
        {
            // The overview can apply its own typed nodata mask without merging large integers.
            return None;
        }
        Some(nodata)
    }

    pub(super) fn dataset_masks(&mut self, request: &ReadRequest) -> Result<Option<Vec<u8>>> {
        if self.raster.has_mask() {
            let options = self.options(request);
            Ok(Some(self.raster.read_resampled_masks_with_sampling(
                &options,
                WindowSampling::Integer,
            )?))
        } else {
            Ok(None)
        }
    }

    fn options(&self, request: &ReadRequest) -> ResampledReadOptions {
        let w = request.window;
        let components = if self.raster.is_complex() { 2 } else { 1 };
        ResampledReadOptions {
            bands: request.bands.iter().map(|b| b * components + 1).collect(),
            window: Some((
                f64::from(w.x),
                f64::from(w.y),
                f64::from(w.width),
                f64::from(w.height),
            )),
            size: (request.width as usize, request.height as usize),
            ..Default::default()
        }
    }

    pub(super) fn read(&mut self, request: &ReadRequest, count: usize) -> Result<Vec<Vec<f64>>> {
        self.read_resampled(&self.options(request), WindowSampling::Integer, count)
    }

    fn read_resampled(
        &mut self,
        options: &ResampledReadOptions,
        sampling: WindowSampling,
        count: usize,
    ) -> Result<Vec<Vec<f64>>> {
        let (result, masks) = self
            .raster
            .read_resampled_with_masks_and_sampling(options, sampling)?;
        let expected = count * options.bands.len();
        ensure!(
            result.raster.data.len() == expected && masks.len() == expected,
            "解码输出与请求尺寸不一致"
        );
        let mut values = result.raster.data.iter_f64();
        let mut bands = Vec::with_capacity(options.bands.len());
        for masks in masks.chunks_exact(count) {
            let mut band = Vec::new();
            band.try_reserve_exact(count).context("预览内存不足")?;
            band.extend(
                values
                    .by_ref()
                    .take(count)
                    .zip(masks)
                    .map(|(value, &mask)| {
                        if mask != 0 && value.is_finite() {
                            value
                        } else {
                            f64::NAN
                        }
                    }),
            );
            bands.push(band);
        }
        Ok(bands)
    }
}

fn common_overview_factor(full: (u32, u32), level: (u32, u32)) -> bool {
    if level.0 == 0 || level.1 == 0 || level.0 > full.0 || level.1 > full.1 {
        return false;
    }
    // A proper .ovr level is ceil(full / reduction) on each axis for the same integer reduction.
    let bounds = |full: u32, level: u32| {
        (
            full.div_ceil(level),
            if level == 1 {
                u32::MAX
            } else {
                (full - 1) / (level - 1)
            },
        )
    };
    let ((min_x, max_x), (min_y, max_y)) = (bounds(full.0, level.0), bounds(full.1, level.1));
    min_x.max(min_y).max(2) <= max_x.min(max_y)
}

fn metadata_items(raster: &LazyRaster, domain: &str, names: &[&str]) -> Vec<(String, String)> {
    names
        .iter()
        .filter_map(|&key| {
            raster
                .metadata_item(key, domain)
                .map(|value| (key.into(), value))
        })
        .collect()
}

fn parse_envi_header(header: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut lines = header.lines().skip(1);
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let mut value = value.trim().to_owned();
        if value.starts_with('{') {
            while !value.contains('}') {
                let Some(next) = lines.next() else { break };
                value.push('\n');
                value.push_str(next);
            }
            value = value
                .trim_start_matches('{')
                .trim_end_matches('}')
                .trim()
                .to_owned();
        }
        fields.push((key.trim().to_ascii_lowercase(), value));
    }
    fields
}

fn envi_transform(map_info: &str) -> Option<[f64; 6]> {
    let fields: Vec<_> = map_info.split(',').map(str::trim).collect();
    let num = |i: usize| fields.get(i)?.parse::<f64>().ok();
    let (col, row, x, y, sx, sy) = (num(1)?, num(2)?, num(3)?, num(4)?, num(5)?, num(6)?);
    let rotation = fields
        .iter()
        .filter_map(|field| field.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("rotation"))
        .and_then(|(_, angle)| angle.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (dx, rx, ry, dy) = if rotation.abs() == 180.0 {
        (sx, 0.0, 0.0, sy)
    } else {
        (sx * cos, sx * sin, sy * sin, -sy * cos)
    };
    let transform = [x - (col - 1.0) * sx, dx, rx, y + (row - 1.0) * sy, ry, dy];
    transform
        .iter()
        .all(|value| value.is_finite())
        .then_some(transform)
}

fn envi_gcps(field: &str) -> Vec<Gcp> {
    let tokens: Vec<_> = field.split(',').map(str::trim).collect();
    tokens
        .chunks_exact(4)
        .enumerate()
        .filter_map(|(index, token)| {
            let number = |i: usize| token[i].parse::<f64>().ok().filter(|n| n.is_finite());
            Some(Gcp {
                id: (index + 1).to_string(),
                info: String::new(),
                pixel: number(0)? - 1.0,
                line: number(1)? - 1.0,
                y: number(2)?,
                x: number(3)?,
                z: 0.0,
            })
        })
        .collect()
}
