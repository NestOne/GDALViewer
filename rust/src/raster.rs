mod gdal_metadata;
mod hfa;
mod hfa_pixels;
mod terrio_reader;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

pub const PREVIEW_LIMIT: u64 = 1_073_741_824;

#[derive(Clone, Debug)]
pub struct RasterInfo {
    pub path: PathBuf,
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub file_size: u64,
    pub bands: Vec<BandInfo>,
    pub overviews: Vec<Overview>,
    pub metadata: Vec<MetadataSection>,
}

impl RasterInfo {
    pub fn preview_allowed(&self) -> bool {
        !self.overviews.is_empty() || self.file_size <= PREVIEW_LIMIT
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Overview {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct MetadataSection {
    pub name: String,
    pub items: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct BandInfo {
    pub name: String,
    pub data_type: String,
    pub role: BandRole,
    pub is_byte: bool,
    pub palette: Option<Vec<[u8; 4]>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BandRole {
    Gray,
    Red,
    Green,
    Blue,
    Alpha,
    Palette,
    Other,
}

impl BandRole {
    fn from_description(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "gray" | "grey" => Self::Gray,
            "red" => Self::Red,
            "green" => Self::Green,
            "blue" => Self::Blue,
            "alpha" => Self::Alpha,
            "palette" => Self::Palette,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RasterWindow {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct ReadRequest {
    pub window: RasterWindow,
    pub width: u32,
    pub height: u32,
    pub bands: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct RasterPixels {
    pub width: u32,
    pub height: u32,
    pub bands: Vec<Vec<f64>>,
}

pub struct RasterReader {
    info: RasterInfo,
    backend: Backend,
    sidecar_overviews: Option<terrio_reader::TerrioReader>,
}

enum Backend {
    Terrio(Box<terrio_reader::TerrioReader>),
    Hfa(Box<hfa::HfaReader>),
}

impl RasterReader {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("无法打开 {}", path.display()))?;
        let file_size = file.metadata()?.len();
        let mut signature = [0; 16];
        let length = file_size.min(signature.len() as u64) as usize;
        file.read_exact(&mut signature[..length])?;
        let signature = &signature[..length];

        let (mut info, backend) = if signature.starts_with(b"EHFA_HEADER_TAG") {
            let (info, reader) = hfa::HfaReader::open(path, file, file_size)
                .with_context(|| format!("无法读取 ERDAS Imagine 文件 {}", path.display()))?;
            (info, Backend::Hfa(Box::new(reader)))
        } else if terrio_reader::is_tiff(signature) {
            let (info, reader) = terrio_reader::TerrioReader::open_tiff(path, file_size)
                .with_context(|| format!("无法读取 TIFF 文件 {}", path.display()))?;
            (info, Backend::Terrio(Box::new(reader)))
        } else if let Some(header) = terrio_reader::envi_header(path) {
            let (info, reader) =
                terrio_reader::TerrioReader::open_envi(path, &header, file_size)
                    .with_context(|| format!("无法读取 ENVI IMG 文件 {}", path.display()))?;
            (info, Backend::Terrio(Box::new(reader)))
        } else {
            bail!(
                "无法识别 {}。支持 TIFF、ERDAS Imagine IMG 和带 ENVI 头文件的 IMG。",
                path.display()
            );
        };
        ensure!(
            info.width > 0 && info.height > 0 && !info.bands.is_empty(),
            "栅格没有可用的尺寸或波段"
        );
        let sidecar_overviews = if info.overviews.is_empty() && !terrio_reader::is_tiff(signature) {
            match terrio_reader::TerrioReader::open_sidecar_overviews(&mut info) {
                Ok(reader) => reader,
                Err(error) => {
                    section(
                        &mut info.metadata,
                        "外部金字塔",
                        vec![("读取状态".into(), error.to_string())],
                    );
                    None
                }
            }
        } else {
            None
        };
        Ok(Self {
            info,
            backend,
            sidecar_overviews,
        })
    }

    pub fn info(&self) -> &RasterInfo {
        &self.info
    }

    pub fn read(&mut self, request: &ReadRequest) -> Result<RasterPixels> {
        ensure!(
            self.info.preview_allowed(),
            "文件大于 1 GiB 且没有金字塔，仅可查看元数据"
        );
        let RasterWindow {
            x,
            y,
            width,
            height,
        } = request.window;
        ensure!(
            width > 0
                && height > 0
                && width <= self.info.width.saturating_sub(x)
                && height <= self.info.height.saturating_sub(y),
            "读取范围超出栅格尺寸"
        );
        ensure!(
            request.width > 0 && request.height > 0,
            "预览的宽度和高度必须大于零"
        );
        ensure!(
            !request.bands.is_empty()
                && request
                    .bands
                    .iter()
                    .all(|&band| band < self.info.bands.len()),
            "请求中没有有效的波段序号"
        );
        let count = (request.width as usize)
            .checked_mul(request.height as usize)
            .context("预览尺寸过大")?;
        count
            .checked_mul(request.bands.len())
            .and_then(|samples| samples.checked_mul(size_of::<f64>()))
            .filter(|&bytes| bytes <= isize::MAX as usize)
            .context("预览尺寸过大")?;

        let bands = self
            .read_pixels(request, count)
            .with_context(|| format!("无法预览 {}", self.info.path.display()))?;
        Ok(RasterPixels {
            width: request.width,
            height: request.height,
            bands,
        })
    }

    fn read_pixels(&mut self, request: &ReadRequest, count: usize) -> Result<Vec<Vec<f64>>> {
        let full = (self.info.width, self.info.height);
        if let Some(overview) = &mut self.sidecar_overviews
            && overview.can_resample_overview(full, request)
        {
            let mut bands = overview.read_overview(full, request, count)?;
            let masks = match &mut self.backend {
                Backend::Terrio(reader) => reader.dataset_masks(request)?,
                Backend::Hfa(_) => None,
            };
            if let Some(masks) = &masks {
                ensure!(
                    masks.len() == count * request.bands.len(),
                    "金字塔有效性掩膜尺寸不一致"
                );
            }
            for (index, (band, &source)) in bands.iter_mut().zip(&request.bands).enumerate() {
                let nodata = match &self.backend {
                    Backend::Terrio(reader) => reader.nodata(source),
                    Backend::Hfa(reader) => reader.nodata(source),
                };
                let mask = masks
                    .as_ref()
                    .map(|values| &values[count * index..count * (index + 1)]);
                for (pixel, value) in band.iter_mut().enumerate() {
                    if nodata == Some(*value) || mask.is_some_and(|mask| mask[pixel] == 0) {
                        *value = f64::NAN;
                    }
                }
            }
            return Ok(bands);
        }
        match &mut self.backend {
            Backend::Terrio(reader) => reader.read(request, count),
            Backend::Hfa(reader) => reader.read(request, count),
        }
    }
}

fn overview_text(overviews: &[Overview]) -> String {
    overviews
        .iter()
        .map(|o| format!("{} × {}", o.width, o.height))
        .collect::<Vec<_>>()
        .join(", ")
}

fn section(
    metadata: &mut Vec<MetadataSection>,
    name: impl Into<String>,
    items: Vec<(String, String)>,
) {
    if !items.is_empty() {
        metadata.push(MetadataSection {
            name: name.into(),
            items,
        });
    }
}

fn dataset_metadata(
    format: &str,
    size: (u32, u32),
    bands: usize,
    file_size: u64,
    files: impl IntoIterator<Item = String>,
    overviews: &[Overview],
) -> Vec<MetadataSection> {
    let mut items = vec![
        ("驱动".into(), format.into()),
        ("栅格尺寸".into(), format!("{} × {}", size.0, size.1)),
        ("波段数".into(), bands.to_string()),
        ("文件大小 (字节)".into(), file_size.to_string()),
    ];
    if !overviews.is_empty() {
        items.push(("金字塔".into(), overview_text(overviews)));
    }
    let mut sections = vec![MetadataSection {
        name: "数据集".into(),
        items,
    }];
    section(
        &mut sections,
        "文件列表",
        files
            .into_iter()
            .enumerate()
            .map(|(i, name)| ((i + 1).to_string(), name))
            .collect(),
    );
    sections
}

fn append_coordinates(
    metadata: &mut Vec<MetadataSection>,
    transform: Option<[f64; 6]>,
    size: (u32, u32),
) {
    let transform = transform.filter(|values| values.iter().all(|value| value.is_finite()));
    if let Some([x, dx, rx, y, ry, dy]) = transform {
        section(
            metadata,
            "仿射变换",
            vec![
                ("原点".into(), format!("({x}, {y})")),
                ("像元尺寸 (X, Y)".into(), format!("({dx}, {dy})")),
                ("旋转与剪切项 (X, Y)".into(), format!("({rx}, {ry})")),
                ("系数".into(), format!("[{x}, {dx}, {rx}, {y}, {ry}, {dy}]")),
            ],
        );
    }
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    section(
        metadata,
        if transform.is_some() {
            "角点与中心坐标"
        } else {
            "角点与中心像素坐标"
        },
        [
            ("左上", 0.0, 0.0),
            ("右上", width, 0.0),
            ("左下", 0.0, height),
            ("右下", width, height),
            ("中心", width / 2.0, height / 2.0),
        ]
        .into_iter()
        .map(|(label, col, row)| {
            let (x, y) = transform.map_or((col, row), |[x, dx, rx, y, ry, dy]| {
                (x + dx * col + rx * row, y + ry * col + dy * row)
            });
            (label.into(), format!("({x}, {y})"))
        })
        .collect(),
    );
}

fn add_number(items: &mut Vec<(String, String)>, label: &str, value: Option<f64>) {
    if let Some(value) = value {
        items.push((label.into(), value.to_string()));
    }
}

fn add_text(items: &mut Vec<(String, String)>, label: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
        items.push((label.into(), value.to_owned()));
    }
}

fn declared_range(items: &mut Vec<(String, String)>, band_items: &[(String, String)]) {
    for (label, key) in [
        ("最小值", "STATISTICS_MINIMUM"),
        ("最大值", "STATISTICS_MAXIMUM"),
    ] {
        if let Some((_, value)) = band_items
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
        {
            add_text(items, label, Some(value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tiff::encoder::{TiffEncoder, colortype};
    use tiff::tags::Tag;

    #[test]
    fn reads_geotiff_band_aliases_from_embedded_metadata_and_pam() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("aliases.tif");
        let mut tiff = TiffEncoder::new(File::create(&path)?)?;
        let mut image = tiff.new_image::<colortype::RGB8>(2, 2)?;
        image.encoder().write_tag(
            Tag::Unknown(42112),
            r#"<GDALMetadata>
  <Item name="BandAlias" sample="0">Coastal &amp; blue</Item>
  <Item name="DESCRIPTION" sample="1" role="description">Greenness reference</Item>
  <Item name="Band Name" sample="1" domain="IMAGERY">Green 560 nm</Item>
  <Item name="BandAlias">Dataset-level value</Item>
</GDALMetadata>"#,
        )?;
        image.write_data(&[0_u8; 12])?;
        drop(tiff);
        fs::write(
            directory.path().join("aliases.tif.aux.xml"),
            r#"<PAMDataset>
  <PAMRasterBand band="3">
    <Description>Band 3 description</Description>
    <Metadata><MDI key="BAND_ALIAS">近红外</MDI></Metadata>
  </PAMRasterBand>
</PAMDataset>"#,
        )?;

        let reader = RasterReader::open(&path)?;
        let names = reader
            .info()
            .bands
            .iter()
            .map(|band| band.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Coastal & blue", "Green 560 nm", "近红外"]);
        Ok(())
    }

    #[test]
    fn uses_the_envi_header_band_names_in_band_order() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("aliases.img");
        fs::write(&path, [0_u8; 12])?;
        fs::write(
            path.with_extension("hdr"),
            "ENVI\nsamples = 2\nlines = 2\nbands = 3\nheader offset = 0\nfile type = ENVI Standard\ndata type = 1\ninterleave = bsq\nbyte order = 0\nband names = {Coastal blue, , Near infrared}\n",
        )?;

        let reader = RasterReader::open(&path)?;
        let names = reader
            .info()
            .bands
            .iter()
            .map(|band| band.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Coastal blue", "波段 2", "Near infrared"]);
        Ok(())
    }
}
