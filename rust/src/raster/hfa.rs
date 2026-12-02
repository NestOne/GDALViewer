//! Seek-based ERDAS Imagine reader. The EHFA entry, layer, block and spill layouts are described
//! by the Imagine dictionary and GDAL's MIT-licensed `frmts/hfa` driver.
//! https://github.com/OSGeo/gdal/tree/master/frmts/hfa

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

use super::gdal_metadata::{Supplemental, append_gcps, band_alias, set_item};
use super::hfa_pixels::PixelType;
use super::{BandInfo, BandRole, Overview, RasterInfo, ReadRequest};
use super::{
    add_number, add_text, append_coordinates, dataset_metadata, declared_range, overview_text,
    section,
};

const FORMAT: &str = "HFA / Erdas Imagine Images (.img)";
const HFA_SIGNATURE: &[u8] = b"EHFA_HEADER_TAG";
const SPILL_SIGNATURE: &[u8] = b"ERDAS_IMG_EXTERNAL_RASTER";
const BLOCK_ENTRY_BYTES: u64 = 14;

pub(super) struct HfaReader {
    sources: Vec<Source>,
    bands: Vec<HfaBand>,
    size: (u32, u32),
}

struct HfaBand {
    base: Layer,
    overviews: Vec<Layer>,
}

struct Layer {
    dims: (u32, u32),
    block: (u32, u32),
    data_type: PixelType,
    kind: Option<&'static str>,
    nodata: Option<f64>,
    storage: Storage,
}

enum Storage {
    Internal {
        source: usize,
        entries: u64,
        compression: bool,
    },
    Spill {
        source: usize,
        validity: u64,
        start: u64,
        stack_count: u64,
        stack_index: u64,
    },
    Unavailable(String),
}

struct Source {
    path: PathBuf,
    file: File,
    length: u64,
}

struct Node {
    next: u32,
    child: u32,
    data: u64,
    size: usize,
    name: String,
    kind: String,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

fn f64_at(bytes: &[u8], at: usize) -> Option<f64> {
    u64_at(bytes, at).map(f64::from_bits)
}

fn name(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

// HFA variable fields have a count and stored offset preceding their inline payload.
fn inline<'a>(bytes: &'a [u8], cursor: &mut usize, item_size: usize) -> Option<&'a [u8]> {
    let count = u32_at(bytes, *cursor)? as usize;
    let start = cursor.checked_add(8)?;
    *cursor = start.checked_add(count.checked_mul(item_size)?)?;
    bytes.get(start..*cursor)
}

impl Source {
    fn open(path: PathBuf) -> Result<Self> {
        let file =
            File::open(&path).with_context(|| format!("无法打开关联文件 {}", path.display()))?;
        Ok(Self {
            length: file.metadata()?.len(),
            path,
            file,
        })
    }

    fn read_at(&mut self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        ensure!(
            offset <= self.length && bytes.len() as u64 <= self.length - offset,
            "Imagine 记录超出文件范围"
        );
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(bytes)?;
        Ok(())
    }

    fn fixed<const N: usize>(&mut self, offset: u64) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.read_at(offset, &mut bytes)?;
        Ok(bytes)
    }

    fn node(&mut self, pos: u32) -> Result<Node> {
        let bytes = self.fixed::<120>(u64::from(pos))?;
        let field = |at| u32_at(&bytes, at).unwrap_or_default();
        Ok(Node {
            next: field(0),
            child: field(12),
            data: u64::from(field(16)),
            size: field(20) as usize,
            name: name(&bytes[24..88]),
            kind: name(&bytes[88..120]),
        })
    }

    fn root(&mut self) -> Result<Node> {
        let header = self.fixed::<20>(0)?;
        ensure!(
            header.starts_with(HFA_SIGNATURE),
            "关联文件没有 EHFA 文件头"
        );
        let offset = u64::from(u32_at(&header, 16).context("Imagine 文件头缺少地址")?);
        let header = self.fixed::<12>(offset)?;
        let root = u32_at(&header, 8)
            .filter(|&offset| offset != 0)
            .context("Imagine 缺少根目录")?;
        self.node(root)
    }

    fn children(&mut self, parent: &Node) -> Result<Vec<Node>> {
        let mut children = Vec::new();
        let mut pos = parent.child;
        let mut visited = HashSet::new();
        while pos != 0 {
            ensure!(visited.insert(pos), "Imagine 节点链包含循环");
            let node = self.node(pos)?;
            pos = node.next;
            children.push(node);
        }
        Ok(children)
    }

    fn header_data(&mut self, node: &Node) -> Result<Vec<u8>> {
        ensure!(node.size <= 8 * 1024 * 1024, "Imagine 元数据节点过大");
        let mut data = vec![0; node.size];
        self.read_at(node.data, &mut data)?;
        Ok(data)
    }

    fn lookup(&mut self, path: &str) -> Result<Option<Node>> {
        let mut node = self.root()?;
        for component in path
            .trim_end_matches(')')
            .split([':', '.'])
            .filter(|part| !part.is_empty())
        {
            let next = self
                .children(&node)?
                .into_iter()
                .find(|child| child.name.eq_ignore_ascii_case(component));
            let Some(next) = next else { return Ok(None) };
            node = next;
        }
        Ok(Some(node))
    }
}

impl HfaReader {
    pub(super) fn open(path: &Path, file: File, file_size: u64) -> Result<(RasterInfo, Self)> {
        let mut reader = Self {
            sources: vec![Source {
                path: path.to_path_buf(),
                file,
                length: file_size,
            }],
            bands: Vec::new(),
            size: (0, 0),
        };
        let root = reader.sources[0].root()?;
        let children = reader.sources[0].children(&root)?;
        let extra = Supplemental::load(path, false);
        let mut band_infos = Vec::new();
        let mut band_sections = Vec::new();
        let mut notes = Vec::new();
        let mut spatial = Vec::new();
        let mut transform = None;
        for node in children
            .iter()
            .filter(|n| n.kind == "Eimg_Layer" && n.size >= 20)
        {
            let index = reader.bands.len();
            let children = reader.sources[0].children(node)?;
            let mut base = reader.layer(0, node, &children)?;
            let pam = extra.bands.get(&index);
            base.nodata = base.nodata.or_else(|| pam.and_then(|values| values.nodata));
            if index == 0 {
                reader.size = base.dims;
                (transform, spatial) = spatial_info(&mut reader.sources[0], &children);
            }
            ensure!(base.dims == reader.size, "Imagine 波段的栅格尺寸不一致");
            let (overview_layers, overview_notes) = reader.overviews(&children, base.dims);
            notes.extend(
                overview_notes
                    .into_iter()
                    .map(|value| (format!("波段 {} 金字塔", index + 1), value)),
            );
            let palette = read_palette(&mut reader.sources[0], &children).unwrap_or_else(|error| {
                notes.push((format!("波段 {} 色表", index + 1), error.to_string()));
                None
            });
            let mut band_metadata = read_metadata(&mut reader.sources[0], &children)?;
            read_statistics(&mut reader.sources[0], &children, &mut band_metadata)?;
            if let Some(value) = base.kind {
                set_item(&mut band_metadata, "LAYER_TYPE", value);
            }
            for (key, value) in extra.band_items(index) {
                set_item(&mut band_metadata, key, value);
            }
            let data_type = base.data_type.name();
            let color_metadata = pam
                .and_then(|p| p.color.as_deref())
                .or_else(|| get_item(&band_metadata, "ColorInterp"))
                .or_else(|| get_item(&band_metadata, "LAYER_COLORINTERP"));
            // HFA explicitly indicates a color table and statistics, but few writers set a band role.
            let color = if palette.is_some() {
                "Palette"
            } else {
                color_metadata.unwrap_or("Undefined")
            };
            let role = BandRole::from_description(color);
            let description = pam
                .and_then(|p| p.description.as_deref())
                .unwrap_or(&node.name)
                .trim();
            let name = extra
                .band_alias(index)
                .or_else(|| band_alias(&band_metadata))
                .or_else(|| (!description.is_empty()).then_some(description))
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("波段 {}", index + 1));
            let mut items = vec![
                ("数据类型".into(), data_type.into()),
                ("颜色解释".into(), color.into()),
                (
                    "块尺寸".into(),
                    format!("{} × {}", base.block.0, base.block.1),
                ),
            ];
            add_text(&mut items, "描述", Some(description));
            if let Some(palette) = &palette {
                items.push(("色表条目".into(), palette.len().to_string()));
            }
            if base.data_type.bits() < 8 {
                items.push(("NBITS".into(), base.data_type.bits().to_string()));
            }
            if base.data_type.is_complex() {
                items.push(("预览值".into(), "实部".into()));
            }
            add_number(&mut items, "NoData", base.nodata);
            if matches!(
                &base.storage,
                Storage::Internal {
                    compression: true,
                    ..
                }
            ) {
                items.push(("COMPRESSION".into(), "RLE".into()));
            }
            let scale = pam
                .and_then(|p| p.scale)
                .or_else(|| get_item(&band_metadata, "SCALE").and_then(|value| value.parse().ok()));
            let offset = pam.and_then(|p| p.offset).or_else(|| {
                get_item(&band_metadata, "OFFSET").and_then(|value| value.parse().ok())
            });
            add_number(&mut items, "比例", scale);
            add_number(&mut items, "偏移", offset);
            add_text(
                &mut items,
                "单位",
                pam.and_then(|p| p.unit.as_deref())
                    .or_else(|| get_item(&band_metadata, "UNITTYPE")),
            );
            declared_range(&mut items, &band_metadata);
            items.append(&mut band_metadata);
            let overview_sizes = collect_overviews(overview_layers.iter());
            if !overview_sizes.is_empty() {
                items.push(("金字塔".into(), overview_text(&overview_sizes)));
            }
            if let Storage::Unavailable(reason) = &base.storage {
                notes.push((format!("波段 {} 像元", index + 1), reason.clone()));
            }
            if let Some(value) = base.nodata {
                // A Float32 tile stores the round-tripped Float32 value even if the metadata was written as Float64.
                if data_type == "Float32" {
                    base.nodata = Some(f64::from(value as f32));
                }
            }
            section(&mut band_sections, format!("波段 {}", index + 1), items);
            band_infos.push(BandInfo {
                name,
                data_type: data_type.into(),
                role,
                is_byte: data_type == "Byte",
                palette,
            });
            reader.bands.push(HfaBand {
                base,
                overviews: overview_layers,
            });
        }
        ensure!(!reader.bands.is_empty(), "Imagine 文件没有可用的波段");
        let overviews = collect_overviews(reader.bands.iter().flat_map(|band| &band.overviews));
        let files = reader.sources.iter().map(|s| s.path.display().to_string());
        let files = files.chain(extra.pam_path.iter().map(|path| path.display().to_string()));
        let mut metadata = dataset_metadata(
            FORMAT,
            reader.size,
            band_infos.len(),
            file_size,
            files,
            &overviews,
        );
        if get_item(&spatial, "WKT").is_none() {
            add_text(&mut spatial, "WKT", extra.srs.as_deref());
        }
        section(&mut metadata, "坐标参考系", spatial);
        append_coordinates(&mut metadata, transform.or(extra.transform), reader.size);
        append_gcps(&mut metadata, &extra.gcps, extra.gcp_srs.as_deref());
        section(
            &mut metadata,
            "元数据",
            read_metadata(&mut reader.sources[0], &children)?,
        );
        metadata.append(&mut band_sections);
        extra.append_sections(&mut metadata, band_infos.len());
        section(&mut metadata, "读取状态", notes);
        let info = RasterInfo {
            path: path.to_path_buf(),
            format: FORMAT.into(),
            width: reader.size.0,
            height: reader.size.1,
            file_size,
            bands: band_infos,
            overviews,
            metadata,
        };
        Ok((info, reader))
    }

    fn layer(&mut self, source: usize, node: &Node, children: &[Node]) -> Result<Layer> {
        ensure!(node.size >= 20, "Imagine 波段头不完整");
        let header = self.sources[source].fixed::<20>(node.data)?;
        let field = |at| u32_at(&header, at).unwrap_or_default();
        let dims = (field(0), field(4));
        let block = (field(12), field(16));
        ensure!(
            dims.0 > 0 && dims.1 > 0 && block.0 > 0 && block.1 > 0,
            "Imagine 的栅格尺寸或块尺寸为零"
        );
        let data_type = PixelType::new(u16_at(&header, 10).context("Imagine 波段头缺少数据类型")?)?;
        let kind = match u16_at(&header, 8) {
            Some(0) => Some("thematic"),
            Some(1) => Some("athematic"),
            _ => None,
        };
        let nodata = find_kind(children, "Eimg_NonInitializedValue")
            .map(|node| {
                self.sources[source]
                    .header_data(node)
                    .map(|data| read_nodata(&data))
            })
            .transpose()?
            .flatten();
        let storage = self
            .storage(source, children, dims, block)
            .unwrap_or_else(|error| Storage::Unavailable(error.to_string()));
        Ok(Layer {
            dims,
            block,
            data_type,
            kind,
            nodata,
            storage,
        })
    }

    fn storage(
        &mut self,
        source: usize,
        children: &[Node],
        dims: (u32, u32),
        block: (u32, u32),
    ) -> Result<Storage> {
        let across = u64::from(dims.0.div_ceil(block.0));
        let down = u64::from(dims.1.div_ceil(block.1));
        if let Some(dms) = find_kind(children, "Edms_State") {
            ensure!(dms.size >= 22, "Imagine 块索引头不完整");
            let data = self.sources[source].fixed::<22>(dms.data)?;
            let count = u64::from(u32_at(&data, 14).unwrap_or_default());
            let entries = dms.data + 22;
            let required = across
                .checked_mul(down)
                .and_then(|n| n.checked_mul(BLOCK_ENTRY_BYTES))
                .context("Imagine 块索引超出大小限制")?;
            ensure!(
                count >= across * down
                    && required <= (dms.size - 22) as u64
                    && entries + required <= self.sources[source].length,
                "Imagine 块索引记录不完整"
            );
            return Ok(Storage::Internal {
                source,
                entries,
                compression: u16_at(&data, 12) == Some(1),
            });
        }
        let dms =
            find_kind(children, "ImgExternalRaster").context("Imagine 波段没有可读取的块索引")?;
        let data = self.sources[source].header_data(dms)?;
        let mut at = 0;
        let file = name(inline(&data, &mut at, 1).context("Imagine 溢出文件名称不完整")?);
        let validity = u64_at(&data, at)
            .and_then(|offset| offset.checked_add(20))
            .context("Imagine 溢出文件掩膜地址无效")?;
        let start = u64_at(&data, at + 8).context("Imagine 溢出文件缺少数据地址")?;
        let stack_count = u64::from(u32_at(&data, at + 16).context("Imagine 溢出文件缺少波段数")?);
        let stack_index =
            u64::from(u32_at(&data, at + 20).context("Imagine 溢出文件缺少波段序号")?);
        ensure!(stack_index < stack_count, "Imagine 溢出文件波段序号无效");
        let side = self.related_source(source, &file, SPILL_SIGNATURE)?;
        let length = self.sources[side].length;
        ensure!(
            validity <= length && across.div_ceil(8) * down <= length - validity && start <= length,
            "Imagine 溢出文件的块索引或数据地址超出文件范围"
        );
        Ok(Storage::Spill {
            source: side,
            validity,
            start,
            stack_count,
            stack_index,
        })
    }

    fn related_source(
        &mut self,
        original: usize,
        filename: &str,
        signature: &[u8],
    ) -> Result<usize> {
        let basename = filename
            .rsplit(['/', '\\'])
            .next()
            .filter(|part| !part.is_empty() && !part.contains(':') && *part != "." && *part != "..")
            .context("Imagine 关联文件名称无效")?;
        let original_path = &self.sources[original].path;
        let mut path = original_path.with_file_name(basename);
        if !path.is_file()
            && let Some(ext) = path.extension().filter(|ext| {
                ["rrd", "ige", "rde"]
                    .iter()
                    .any(|candidate| ext.eq_ignore_ascii_case(candidate))
            })
        {
            let alternate = original_path.with_extension(ext);
            if alternate.is_file() {
                path = alternate;
            }
        }
        if let Some(index) = self.sources.iter().position(|s| s.path == path) {
            return Ok(index);
        }
        let mut file = Source::open(path)?;
        let mut actual = vec![0; signature.len()];
        file.read_at(0, &mut actual)?;
        ensure!(
            actual == signature,
            "关联文件 {} 的文件头无效",
            file.path.display()
        );
        let index = self.sources.len();
        self.sources.push(file);
        Ok(index)
    }

    fn overviews(&mut self, children: &[Node], full: (u32, u32)) -> (Vec<Layer>, Vec<String>) {
        let mut levels = Vec::new();
        let mut notes = Vec::new();
        for node in children
            .iter()
            .filter(|child| child.kind == "Eimg_Layer_SubSample")
        {
            self.try_overview(0, node, full, &mut levels, &mut notes);
        }
        if let Some(node) = find_kind(children, "Eimg_RRDNamesList") {
            match self.sources[0]
                .header_data(node)
                .and_then(|data| overview_references(&data))
            {
                Ok(references) => {
                    for reference in references {
                        if let Some((file, node_path)) = reference.split_once("(:") {
                            match self
                                .related_source(0, file, HFA_SIGNATURE)
                                .and_then(|source| {
                                    Ok((source, self.sources[source].lookup(node_path)?))
                                }) {
                                Ok((source, Some(node))) => {
                                    self.try_overview(source, &node, full, &mut levels, &mut notes)
                                }
                                Ok((_, None)) => {
                                    notes.push(format!("金字塔条目不存在 ({reference})"))
                                }
                                Err(error) => notes.push(error.to_string()),
                            }
                        }
                    }
                }
                Err(error) => notes.push(error.to_string()),
            }
        }
        (levels, notes)
    }

    fn try_overview(
        &mut self,
        source: usize,
        node: &Node,
        full: (u32, u32),
        levels: &mut Vec<Layer>,
        notes: &mut Vec<String>,
    ) {
        let result = self.sources[source]
            .children(node)
            .and_then(|children| self.layer(source, node, &children));
        match result {
            Ok(level) if level.dims.0 <= full.0 && level.dims.1 <= full.1 && level.dims != full => {
                if let Storage::Unavailable(reason) = &level.storage {
                    notes.push(reason.clone());
                } else if !levels.iter().any(|existing| existing.dims == level.dims) {
                    levels.push(level);
                }
            }
            Err(error) => notes.push(error.to_string()),
            _ => (),
        }
    }

    pub(super) fn nodata(&self, band: usize) -> Option<f64> {
        self.bands[band].base.nodata
    }

    pub(super) fn read(&mut self, request: &ReadRequest, count: usize) -> Result<Vec<Vec<f64>>> {
        let mut output = Vec::with_capacity(request.bands.len());
        let full = self.size;
        let window = request.window;
        let desired = (f64::from(window.width) / f64::from(request.width))
            .min(f64::from(window.height) / f64::from(request.height));
        let mut bytes = Vec::new();
        let mut decompressed = Vec::new();
        for &index in &request.bands {
            let band = &self.bands[index];
            let factor = |layer: &Layer| {
                (f64::from(full.0) / f64::from(layer.dims.0))
                    .min(f64::from(full.1) / f64::from(layer.dims.1))
            };
            let layer = band
                .overviews
                .iter()
                .filter(|layer| factor(layer) < desired * 1.2 + 0.1)
                .max_by(|left, right| factor(left).total_cmp(&factor(right)))
                .unwrap_or(&band.base);
            let xs = samples(window.x, window.width, request.width, full.0, layer.dims.0);
            let ys = samples(
                window.y,
                window.height,
                request.height,
                full.1,
                layer.dims.1,
            );
            let nodata = layer.nodata.or(band.base.nodata);
            let mut values = Vec::new();
            values.try_reserve_exact(count).context("预览内存不足")?;
            values.resize(count, f64::NAN);
            let mut row = 0;
            while row < ys.len() {
                let by = ys[row] / layer.block.1;
                let row_end = row + ys[row..].partition_point(|&y| y / layer.block.1 == by);
                let mut col = 0;
                while col < xs.len() {
                    let bx = xs[col] / layer.block.0;
                    let col_end = col + xs[col..].partition_point(|&x| x / layer.block.0 == bx);
                    if let Some(compressed) =
                        layer.read_block(&mut self.sources, (bx, by), &mut bytes)?
                    {
                        let tile_pixels = layer.block.0 as usize * layer.block.1 as usize;
                        if compressed {
                            layer
                                .data_type
                                .uncompress(&bytes, tile_pixels, &mut decompressed)?;
                        }
                        for (dy, &y) in ys[row..row_end].iter().enumerate() {
                            let source_row = (y % layer.block.1) as usize * layer.block.0 as usize;
                            for (dx, &x) in xs[col..col_end].iter().enumerate() {
                                let source_index = source_row + (x % layer.block.0) as usize;
                                let value = if compressed {
                                    layer
                                        .data_type
                                        .compressed_sample(decompressed[source_index])
                                } else {
                                    layer
                                        .data_type
                                        .sample(&bytes, source_index)
                                        .context("Imagine 块缺少样本")?
                                };
                                if value.is_finite() && nodata != Some(value) {
                                    values[(row + dy) * xs.len() + col + dx] = value;
                                }
                            }
                        }
                    }
                    col = col_end;
                }
                row = row_end;
            }
            output.push(values);
        }
        Ok(output)
    }
}

impl Layer {
    fn read_block(
        &self,
        sources: &mut [Source],
        tile: (u32, u32),
        bytes: &mut Vec<u8>,
    ) -> Result<Option<bool>> {
        let across = u64::from(self.dims.0.div_ceil(self.block.0));
        let tile_index = u64::from(tile.1) * across + u64::from(tile.0);
        let raw_bytes = u64::from(self.block.0)
            .checked_mul(u64::from(self.block.1))
            .and_then(|n| n.checked_mul(self.data_type.bits() as u64))
            .context("Imagine 块尺寸超出大小限制")?
            .div_ceil(8);
        let (source, offset, length, compressed) = match &self.storage {
            Storage::Internal {
                source, entries, ..
            } => {
                let entry =
                    sources[*source].fixed::<14>(entries + BLOCK_ENTRY_BYTES * tile_index)?;
                if u16_at(&entry, 10) == Some(0) {
                    return Ok(None);
                }
                let offset = u64::from(u32_at(&entry, 2).unwrap_or_default());
                let length = u64::from(u32_at(&entry, 6).unwrap_or_default());
                (*source, offset, length, u16_at(&entry, 12) != Some(0))
            }
            Storage::Spill {
                source,
                validity,
                start,
                stack_count,
                stack_index,
            } => {
                let flags_at =
                    validity + u64::from(tile.1) * across.div_ceil(8) + u64::from(tile.0 / 8);
                let [flags] = sources[*source].fixed::<1>(flags_at)?;
                if flags & (1 << (tile.0 % 8)) == 0 {
                    return Ok(None);
                }
                let offset = tile_index
                    .checked_mul(*stack_count)
                    .and_then(|n| n.checked_add(*stack_index))
                    .and_then(|n| n.checked_mul(raw_bytes))
                    .and_then(|n| n.checked_add(*start))
                    .context("Imagine 溢出文件块地址无效")?;
                (*source, offset, raw_bytes, false)
            }
            Storage::Unavailable(reason) => bail!("{reason}"),
        };
        let length = if compressed {
            length
        } else {
            length.min(raw_bytes)
        };
        ensure!(length <= 256 * 1024 * 1024, "Imagine 块超过 256 MiB");
        ensure!(
            compressed || length == raw_bytes,
            "Imagine 无压缩块的样本不完整"
        );
        let length = length as usize;
        bytes.clear();
        bytes
            .try_reserve_exact(length)
            .context("Imagine 块内存不足")?;
        bytes.resize(length, 0);
        sources[source].read_at(offset, bytes)?;
        Ok(Some(compressed))
    }
}

fn samples(start: u32, size: u32, count: u32, full: u32, level: u32) -> Vec<u32> {
    let step = f64::from(size) / f64::from(count);
    let ratio = f64::from(level) / f64::from(full);
    (0..count)
        .map(|i| {
            let source = (f64::from(start) + (f64::from(i) + 0.5) * step) * ratio;
            (source as u32).min(level - 1)
        })
        .collect()
}

fn collect_overviews<'a>(layers: impl Iterator<Item = &'a Layer>) -> Vec<Overview> {
    let mut dims = layers.map(|layer| layer.dims).collect::<Vec<_>>();
    dims.sort_unstable_by(|left, right| right.cmp(left));
    dims.dedup();
    dims.into_iter()
        .map(|(width, height)| Overview { width, height })
        .collect()
}

fn find_kind<'a>(nodes: &'a [Node], kind: &str) -> Option<&'a Node> {
    nodes.iter().find(|node| node.kind == kind)
}

fn find_name<'a>(nodes: &'a [Node], name: &str) -> Option<&'a Node> {
    nodes
        .iter()
        .find(|node| node.name.eq_ignore_ascii_case(name))
}

fn get_item<'a>(items: &'a [(String, String)], key: &str) -> Option<&'a str> {
    items
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

fn overview_references(data: &[u8]) -> Result<Vec<String>> {
    let mut cursor = 0;
    inline(data, &mut cursor, 1).context("Imagine 金字塔算法字段不完整")?;
    let count = u32_at(data, cursor).context("Imagine 金字塔缺少条目数")?;
    cursor += 8;
    (0..count)
        .map(|_| {
            inline(data, &mut cursor, 1)
                .map(name)
                .context("Imagine 金字塔名称不完整")
        })
        .collect()
}

fn read_nodata(data: &[u8]) -> Option<f64> {
    let code = u16_at(data, 16)?;
    PixelType::new(code).ok()?.sample(data.get(20..)?, 0)
}

fn read_metadata(source: &mut Source, children: &[Node]) -> Result<Vec<(String, String)>> {
    let Some(table) = find_name(children, "GDAL_MetaData") else {
        return Ok(Vec::new());
    };
    let mut items = Vec::new();
    for column in source
        .children(table)?
        .into_iter()
        .filter(|node| node.kind == "Edsc_Column" && node.size >= 14)
    {
        let data = source.fixed::<14>(column.data)?;
        let length = u32_at(&data, 10).unwrap_or_default() as usize;
        if u16_at(&data, 8) == Some(3)
            && u32_at(&data, 0) == Some(1)
            && (1..=8 * 1024 * 1024).contains(&length)
        {
            let mut value = vec![0; length];
            source.read_at(u64::from(u32_at(&data, 4).unwrap_or_default()), &mut value)?;
            items.push((column.name, name(&value)));
        }
    }
    Ok(items)
}

fn read_statistics(
    source: &mut Source,
    children: &[Node],
    items: &mut Vec<(String, String)>,
) -> Result<()> {
    if let Some(stats) = find_kind(children, "Esta_Statistics") {
        let data = source.header_data(stats)?;
        for (i, key) in [
            "STATISTICS_MINIMUM",
            "STATISTICS_MAXIMUM",
            "STATISTICS_MEAN",
            "STATISTICS_MEDIAN",
            "STATISTICS_MODE",
            "STATISTICS_STDDEV",
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = f64_at(&data, i * 8).filter(|value| value.is_finite())
                && get_item(items, key).is_none()
            {
                items.push((key.into(), value.to_string()));
            }
        }
    }
    if let Some(table) = find_name(children, "Descriptor_Table") {
        let columns = source.children(table)?;
        if let Some(bin) = find_kind(&columns, "Edsc_BinFunction") {
            let data = source.header_data(bin)?;
            if let Some(count) = u32_at(&data, 0).filter(|&count| count > 0) {
                if get_item(items, "STATISTICS_HISTONUMBINS").is_none() {
                    items.push(("STATISTICS_HISTONUMBINS".into(), count.to_string()));
                }
                for (label, at) in [("STATISTICS_HISTOMIN", 6), ("STATISTICS_HISTOMAX", 14)] {
                    if let Some(value) = f64_at(&data, at).filter(|value| value.is_finite())
                        && get_item(items, label).is_none()
                    {
                        items.push((label.into(), value.to_string()));
                    }
                }
            }
        }
    }
    Ok(())
}

fn read_palette(source: &mut Source, children: &[Node]) -> Result<Option<Vec<[u8; 4]>>> {
    let Some(table) = find_name(children, "Descriptor_Table") else {
        return Ok(None);
    };
    let columns = source.children(table)?;
    let Some(red) = find_name(&columns, "Red") else {
        return Ok(None);
    };
    let red_header = source.fixed::<14>(red.data)?;
    let count = u32_at(&red_header, 0).unwrap_or_default() as usize;
    ensure!((1..=65_536).contains(&count), "Imagine 色表条目数无效");
    let mut colors = vec![[255; 4]; count];
    for (channel, column) in ["Red", "Green", "Blue", "Opacity"].into_iter().enumerate() {
        if let Some(column) = find_name(&columns, column) {
            let header = source.fixed::<14>(column.data)?;
            ensure!(
                u32_at(&header, 0) == Some(count as u32) && u16_at(&header, 8) == Some(1),
                "Imagine 色表列的类型或条目数无效"
            );
            let mut data = vec![0; count * 8];
            source.read_at(u64::from(u32_at(&header, 4).unwrap_or_default()), &mut data)?;
            for (i, color) in colors.iter_mut().enumerate() {
                let value = f64_at(&data, i * 8).unwrap_or_default();
                color[channel] = (value * 256.0).clamp(0.0, 255.0) as u8;
            }
        }
    }
    if let Some(bins) = find_name(&columns, "#Bin_Function840#") {
        let data = source.header_data(bins)?;
        if let Some(indexes) = palette_indexes(&data, count) {
            let max = indexes.iter().copied().max().unwrap_or_default();
            let mut mapped = vec![[0; 4]; max + 1];
            for (index, color) in indexes.into_iter().zip(colors) {
                mapped[index] = color;
            }
            colors = mapped;
        }
    }
    Ok(Some(colors))
}

fn palette_indexes(data: &[u8], count: usize) -> Option<Vec<usize>> {
    let mut cursor = 12;
    if inline(data, &mut cursor, 1).map(name)?.as_str() != "BFUnique" {
        return None;
    }
    inline(data, &mut cursor, 1)?;
    let object = inline(data, &mut cursor, 1)?;
    let values = object.get(24..)?;
    (0..count)
        .map(|i| {
            let value = f64_at(values, i * 8)?;
            ((0.0..=65_535.0).contains(&value) && value.fract() == 0.0).then_some(value as usize)
        })
        .collect()
}

fn spatial_info(
    source: &mut Source,
    children: &[Node],
) -> (Option<[f64; 6]>, Vec<(String, String)>) {
    let mut spatial = Vec::new();
    let mut transform = None;
    if let Some(map) =
        find_kind(children, "Eprj_MapInfo").and_then(|node| source.header_data(node).ok())
    {
        let mut cursor = 0;
        let projection = inline(&map, &mut cursor, 1).map(name);
        add_text(&mut spatial, "投影名称", projection.as_deref());
        if let Some((affine, units)) = map_transform(&map, cursor) {
            transform = Some(affine);
            add_text(&mut spatial, "地图单位", Some(&units));
        }
    }
    if transform.is_none() {
        transform = find_name(children, "MapToPixelXForm")
            .and_then(|node| source.children(node).ok())
            .and_then(|steps| {
                if find_name(&steps, "XForm1").is_some() {
                    return None;
                }
                find_name(&steps, "XForm0")
                    .filter(|step| step.kind == "Efga_Polynomial")
                    .and_then(|step| source.header_data(step).ok())
                    .and_then(|data| polynomial_transform(&data))
            });
    }
    let mut native_epsg = None;
    if let Some(projection) = find_kind(children, "Eprj_ProParameters") {
        let datum = source
            .children(projection)
            .ok()
            .and_then(|children| {
                find_kind(&children, "Eprj_Datum").and_then(|node| source.header_data(node).ok())
            })
            .and_then(|data| inline(&data, &mut 0, 1).map(name));
        if let Ok(data) = source.header_data(projection) {
            let mut at = 6;
            let number = u32_at(&data, 2);
            let _executable = inline(&data, &mut at, 1);
            let projection_name = inline(&data, &mut at, 1).map(name);
            if spatial.is_empty() {
                add_text(&mut spatial, "投影名称", projection_name.as_deref());
            }
            if let Some(number) = number {
                spatial.push(("Imagine 投影编号".into(), number.to_string()));
            }
            let zone = u32_at(&data, at).map(|zone| zone as i32);
            if number == Some(1)
                && let Some(zone) = zone
            {
                spatial.push(("UTM 分区".into(), zone.to_string()));
            }
            at += 4;
            let parameters = inline(&data, &mut at, 8)
                .map(|bytes| {
                    bytes
                        .chunks_exact(8)
                        .filter_map(|sample| f64_at(sample, 0))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !parameters.is_empty() {
                spatial.push(("Imagine 投影参数".into(), format!("{parameters:?}")));
            }
            // The spheroid pointer is followed by its name and the semiaxes in metres.
            if u32_at(&data, at).is_some_and(|count| count > 0) {
                at += 8;
                let ellipsoid = inline(&data, &mut at, 1).map(name);
                add_text(&mut spatial, "椭球体", ellipsoid.as_deref());
                add_number(&mut spatial, "椭球长半轴", f64_at(&data, at));
                add_number(&mut spatial, "椭球短半轴", f64_at(&data, at + 8));
            }
            if let (Some(number), Some(datum)) = (number, datum.as_deref()) {
                native_epsg = native_epsg_code(
                    number,
                    zone,
                    &parameters,
                    datum,
                    get_item(&spatial, "地图单位"),
                );
            }
        }
        add_text(&mut spatial, "基准面", datum.as_deref());
    }
    if let Some(wkt) = find_name(children, "ProjectionX")
        .and_then(|node| source.header_data(node).ok())
        .and_then(|projection| {
            let marker = b"PE_COORDSYS,.";
            projection
                .windows(marker.len())
                .position(|window| window == marker)
                .and_then(|pos| projection.get(pos + 30..))
                .map(name)
        })
    {
        let crs = terrio::crs::SpatialRef::from_wkt(&wkt);
        if let Some(code) = crs.epsg.or(native_epsg) {
            spatial.push(("EPSG".into(), code.to_string()));
        } else if let Some(code) = crs.esri {
            spatial.push(("ESRI".into(), code.to_string()));
        }
        add_text(&mut spatial, "WKT", Some(&wkt));
    } else if let Some(code) = native_epsg {
        spatial.push(("EPSG".into(), code.to_string()));
        let crs = terrio::crs::SpatialRef::from_epsg(code).ok();
        add_text(
            &mut spatial,
            "WKT",
            crs.and_then(|value| value.to_wkt()).as_deref(),
        );
    }
    (transform, spatial)
}

fn native_epsg_code(
    method: u32,
    zone: Option<i32>,
    params: &[f64],
    datum: &str,
    unit: Option<&str>,
) -> Option<u32> {
    let datum = datum.to_ascii_lowercase().replace([' ', '_', '-'], "");
    let geographic = match datum.as_str() {
        "wgs84" | "wgs1984" => 4326,
        "wgs72" | "wgs1972" => 4322,
        "nad27" | "northamericandatum1927" | "northamerican1927" => 4267,
        "nad83" | "northamericandatum1983" | "northamerican1983" => 4269,
        "gda94" | "geocentricdatumofaustralia1994" => 4283,
        "gda2020" | "geocentricdatumofaustralia2020" => 7844,
        _ => return None,
    };
    if method == 0 {
        return Some(geographic);
    }
    if !unit.is_some_and(|unit| {
        matches!(
            unit.to_ascii_lowercase().as_str(),
            "m" | "meter" | "meters" | "metre" | "metres"
        )
    }) {
        return None;
    }
    let (zone, south) = match method {
        1 => (zone?.unsigned_abs(), *params.get(3)? < 0.0),
        9 => {
            let (&scale, &longitude, &latitude, &easting, &northing) = (
                params.get(2)?,
                params.get(4)?,
                params.get(5)?,
                params.get(6)?,
                params.get(7)?,
            );
            // Legacy files may encode UTM with the generic Transverse Mercator method.
            let longitude = longitude.to_degrees();
            let zone = ((longitude + 183.0) / 6.0).round();
            if (scale - 0.9996).abs() > 1e-10
                || latitude.abs() > 1e-10
                || (longitude - (zone * 6.0 - 183.0)).abs() > 1e-8
                || (easting - 500_000.0).abs() > 0.001
                || !(northing.abs() < 0.001 || (northing - 10_000_000.0).abs() < 0.001)
            {
                return None;
            }
            (zone as u32, northing > 0.001)
        }
        _ => return None,
    };
    Some(match (geographic, zone, south) {
        (4326, 1..=60, false) => 32600 + zone,
        (4326, 1..=60, true) => 32700 + zone,
        (4322, 1..=60, false) => 32200 + zone,
        (4322, 1..=60, true) => 32300 + zone,
        (4267, 3..=22, false) => 26700 + zone,
        (4269, 1..=23, false) => 26900 + zone,
        (4283, 48..=58, true) => 28300 + zone,
        (7844, 46..=59, true) => 7800 + zone,
        _ => return None,
    })
}

fn map_transform(data: &[u8], mut cursor: usize) -> Option<([f64; 6], String)> {
    let upper = inline(data, &mut cursor, 16)?;
    let lower = inline(data, &mut cursor, 16)?;
    let pixel = inline(data, &mut cursor, 16)?;
    let units = inline(data, &mut cursor, 1).map(name).unwrap_or_default();
    let x = f64_at(upper, 0)?;
    let y = f64_at(upper, 8)?;
    let bottom = f64_at(lower, 8)?;
    let mut sx = f64_at(pixel, 0)?;
    let mut sy = f64_at(pixel, 8)?;
    if y >= bottom {
        sy = -sy;
    }
    if sx == 0.0 {
        sx = 1.0;
    }
    if sy == 0.0 {
        sy = 1.0;
    }
    let mut transform = [x - sx * 0.5, sx, 0.0, y - sy * 0.5, 0.0, sy];
    if units.eq_ignore_ascii_case("ds") {
        transform.iter_mut().for_each(|value| *value /= 3600.0);
    }
    Some((transform, units))
}

fn polynomial_transform(data: &[u8]) -> Option<[f64; 6]> {
    if [
        u32_at(data, 0)?,
        u32_at(data, 4)?,
        u32_at(data, 8)?,
        u32_at(data, 12)?,
    ] != [1, 2, 2, 3]
    {
        return None;
    }
    let mut cursor = 16;
    inline(data, &mut cursor, 4)?;
    let mut base_data = || {
        let header = cursor.checked_add(8)?;
        let size =
            (u32_at(data, header)? as usize).checked_mul(u32_at(data, header + 4)? as usize)?;
        if u16_at(data, header + 8)? != 10 {
            return None;
        }
        let start = header + 12;
        cursor = start.checked_add(size.checked_mul(8)?)?;
        data.get(start..cursor)
    };
    let matrix = base_data()?;
    let vector = base_data()?;
    let (a, c, b, d) = (
        f64_at(matrix, 0)?,
        f64_at(matrix, 8)?,
        f64_at(matrix, 16)?,
        f64_at(matrix, 24)?,
    );
    let (u, v) = (f64_at(vector, 0)?, f64_at(vector, 8)?);
    let determinant = a * d - b * c;
    if determinant.abs() < 1e-15 {
        return None;
    }
    let (dx, rx, ry, dy) = (
        d / determinant,
        -b / determinant,
        -c / determinant,
        a / determinant,
    );
    Some([
        -(u + 0.5) * dx - (v + 0.5) * rx,
        dx,
        rx,
        -(u + 0.5) * ry - (v + 0.5) * dy,
        ry,
        dy,
    ])
}
