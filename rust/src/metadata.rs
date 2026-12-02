use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::iter;
use std::path::{Path, PathBuf};

use gdalviewer::raster::{BandRole, MetadataSection, RasterInfo};

use crate::i18n::Language;

#[derive(Clone, Copy)]
pub enum Section<'a> {
    Dataset(&'a RasterInfo),
    Bands(&'a RasterInfo),
    Overviews(&'a RasterInfo),
    Source(usize, &'a MetadataSection),
}

pub fn sections(info: &RasterInfo) -> impl Iterator<Item = Section<'_>> {
    let source = || {
        info.metadata
            .iter()
            .enumerate()
            .map(|(index, section)| Section::Source(index, section))
    };
    iter::once(Section::Dataset(info))
        .chain(source().filter(|section| section.expanded() == Some(true)))
        .chain([Section::Bands(info), Section::Overviews(info)])
        .chain(source().filter(|section| section.expanded() == Some(false)))
}

impl<'a> Section<'a> {
    pub fn id(self) -> (&'static str, usize) {
        match self {
            Self::Dataset(_) => ("raster dataset summary", 0),
            Self::Bands(_) => ("raster band information", 0),
            Self::Overviews(_) => ("raster overviews", 0),
            Self::Source(index, _) => ("raster metadata section", index),
        }
    }

    pub fn expanded(self) -> Option<bool> {
        match self {
            Self::Dataset(_) => None,
            Self::Source(_, section) => {
                Some(matches!(section.name.as_str(), "坐标参考系" | "仿射变换"))
            }
            _ => Some(false),
        }
    }

    pub fn title(self, language: Language) -> String {
        match self {
            Self::Dataset(_) => language.tr("数据集").to_owned(),
            Self::Bands(info) => {
                language.format_logical("波段信息 ({0})", &[&info.bands.len().to_string()])
            }
            Self::Overviews(info) => {
                language.format_logical("金字塔 ({0})", &[&info.overviews.len().to_string()])
            }
            Self::Source(_, section) => language.metadata_logical(match section.name.as_str() {
                "数据集" => "数据集详情",
                name => name,
            }),
        }
    }

    pub fn fields(self, language: Language) -> Vec<Field<'a>> {
        match self {
            Self::Dataset(info) => dataset_fields(info, language),
            Self::Bands(info) => info
                .bands
                .iter()
                .enumerate()
                .map(|(index, band)| {
                    let role = language.tr(role_label(&band.role));
                    Field::new(
                        band_name(language, info, index),
                        format!("{} · {role}", band.data_type),
                    )
                    .localized(language)
                })
                .collect(),
            Self::Overviews(info) if info.overviews.is_empty() => vec![Field {
                label: None,
                value: Cow::Borrowed(language.tr("无金字塔")),
                raw: None,
                rtl: language.rtl(),
                hint: None,
            }],
            Self::Overviews(info) => info
                .overviews
                .iter()
                .enumerate()
                .map(|(index, overview)| {
                    Field::new(
                        language.format_logical("级别 {0}", &[&(index + 1).to_string()]),
                        format!("{} × {} px", overview.width, overview.height),
                    )
                })
                .collect(),
            Self::Source(_, section) => {
                let diagnostic = matches!(
                    section.name.as_str(),
                    "读取状态" | "元数据读取状态" | "外部金字塔"
                );
                section
                    .items
                    .iter()
                    .map(|(key, value)| {
                        let label = language.metadata_logical(key);
                        let translated = if diagnostic {
                            Some(Cow::Owned(crate::diagnostics::localize(language, value)))
                        } else {
                            language.metadata_value(key, value).map(Cow::Borrowed)
                        };
                        if let Some(translated) = translated {
                            Field {
                                raw: Some(value),
                                ..Field::new(label, translated).localized(language)
                            }
                        } else {
                            Field::new(label, value.as_str())
                        }
                    })
                    .collect()
            }
        }
    }

    pub fn text(self, language: Language) -> String {
        let mut text = String::new();
        append_section(&mut text, &self.title(language), &self.fields(language));
        text
    }
}

pub struct Field<'a> {
    pub label: Option<String>,
    pub value: Cow<'a, str>,
    raw: Option<&'a str>,
    pub rtl: bool,
    pub hint: Option<String>,
}

impl<'a> Field<'a> {
    fn new(label: impl Into<String>, value: impl Into<Cow<'a, str>>) -> Self {
        Self {
            label: Some(label.into()),
            value: value.into(),
            raw: None,
            rtl: false,
            hint: None,
        }
    }

    fn localized(mut self, language: Language) -> Self {
        self.rtl = language.rtl();
        self
    }

    pub fn raw(&self) -> &str {
        self.raw.unwrap_or(&self.value)
    }
}

fn dataset_fields(info: &RasterInfo, language: Language) -> Vec<Field<'_>> {
    let mut size = Field::new(
        language.tr("文件大小"),
        human_bytes(info.file_size, language),
    )
    .localized(language);
    size.hint = Some(language.format_logical("{0} 字节", &[&info.file_size.to_string()]));
    vec![
        Field::new(language.tr("文件名"), file_name(&info.path)),
        Field::new(language.tr("格式"), info.format.as_str()),
        Field::new(
            language.tr("像素尺寸"),
            format!("{} × {} px", info.width, info.height),
        ),
        Field::new(language.tr("波段数"), info.bands.len().to_string()),
        size,
        Field::new(language.tr("文件路径"), info.path.to_string_lossy()),
    ]
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn band_name(language: Language, info: &RasterInfo, index: usize) -> String {
    let Some(band) = info.bands.get(index) else {
        return language.tr("无可用波段").to_owned();
    };
    let number = (index + 1).to_string();
    let name = band.name.trim();
    if name.is_empty() || name.strip_prefix("波段 ") == Some(number.as_str()) {
        language.format_logical("波段 {0}", &[&number])
    } else {
        format!("{number} · {name}")
    }
}

fn human_bytes(size: u64, language: Language) -> String {
    const UNITS: [(u64, &str); 3] = [(1 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")];
    for (scale, unit) in UNITS {
        if size >= scale {
            return format!("{:.2} {unit}", size as f64 / scale as f64);
        }
    }
    language.format_logical("{0} 字节", &[&size.to_string()])
}

fn role_label(role: &BandRole) -> &'static str {
    match role {
        BandRole::Gray => "灰度",
        BandRole::Red => "红色",
        BandRole::Green => "绿色",
        BandRole::Blue => "蓝色",
        BandRole::Alpha => "透明度",
        BandRole::Palette => "调色板",
        BandRole::Other => "未指定",
    }
}

fn append_section(text: &mut String, title: &str, fields: &[Field<'_>]) {
    text.push('[');
    text.push_str(title);
    text.push_str("]\n");
    for field in fields {
        if let Some(label) = &field.label {
            text.push_str(label);
            text.push_str(if field.value.contains('\n') {
                ":\n"
            } else {
                ": "
            });
        }
        text.push_str(&field.value);
        text.push('\n');
    }
}

pub fn document_text(info: &RasterInfo, language: Language) -> String {
    let mut text = String::new();
    for section in sections(info) {
        if !text.is_empty() {
            text.push('\n');
        }
        append_section(
            &mut text,
            &section.title(language),
            &section.fields(language),
        );
    }
    text
}

pub fn export(info: &RasterInfo, language: Language, directory: &Path) -> io::Result<PathBuf> {
    let mut stem = info
        .path
        .file_stem()
        .unwrap_or(OsStr::new("raster"))
        .to_owned();
    stem.push(".meta");
    let text = document_text(info, language);
    let mut number = 1;
    loop {
        let mut name = stem.clone();
        if number > 1 {
            name.push(format!("_{number}"));
        }
        name.push(".txt");
        let path = directory.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(text.as_bytes()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gdalviewer::raster::{BandInfo, BandRole, MetadataSection, Overview};
    use std::fs;

    fn raster() -> RasterInfo {
        RasterInfo {
            path: PathBuf::from("影像.final.tif"),
            format: "GTiff / GeoTIFF".into(),
            width: 800,
            height: 600,
            file_size: 4096,
            bands: vec![BandInfo {
                name: "波段 1".into(),
                data_type: "UInt16".into(),
                role: BandRole::Gray,
                is_byte: false,
                palette: None,
            }],
            overviews: vec![Overview {
                width: 400,
                height: 300,
            }],
            metadata: vec![
                MetadataSection {
                    name: "数据集".into(),
                    items: vec![("BYTE_ORDER".into(), "Big endian".into())],
                },
                MetadataSection {
                    name: "坐标参考系".into(),
                    items: vec![("WKT".into(), "LOCAL_CS[\"测量\",\n  UNIT[\"m\",1]]".into())],
                },
                MetadataSection {
                    name: "波段 1".into(),
                    items: vec![("Description".into(), "first\n  second".into())],
                },
            ],
        }
    }

    #[test]
    fn report_contains_summary_and_full_contents_of_folded_sections() {
        let info = raster();
        let text = document_text(&info, Language::English);
        assert!(text.starts_with("[Dataset]\n"));
        assert!(text.contains("File name: 影像.final.tif"));
        assert!(text.contains("800 × 600 px"));
        assert!(text.contains("WKT:\nLOCAL_CS[\"测量\",\n  UNIT[\"m\",1]]"));
        assert!(text.contains("400 × 300 px"));
        assert!(text.contains("Description:\nfirst\n  second"));
        assert!(text.find("WKT:").unwrap() < text.find("BYTE_ORDER:").unwrap());
        let arabic = document_text(&info, Language::Arabic);
        assert!(arabic.contains(Language::Arabic.tr("大端序")));
        assert!(
            !arabic
                .chars()
                .any(|ch| ('\u{FE70}'..='\u{FEFF}').contains(&ch))
        );
    }

    #[test]
    fn export_chooses_available_names_and_preserves_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let info = raster();
        let original = directory.path().join("影像.final.meta.txt");
        fs::write(&original, "keep existing").unwrap();

        let first = export(&info, Language::English, directory.path()).unwrap();
        let second = export(&info, Language::English, directory.path()).unwrap();

        assert_eq!(first, directory.path().join("影像.final.meta_2.txt"));
        assert_eq!(second, directory.path().join("影像.final.meta_3.txt"));
        assert_eq!(fs::read_to_string(original).unwrap(), "keep existing");
        assert_eq!(
            fs::read_to_string(first).unwrap(),
            document_text(&info, Language::English)
        );
    }
}
