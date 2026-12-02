use std::path::PathBuf;

use anyhow::Result;
use gdalviewer::raster::{
    BandRole, PREVIEW_LIMIT, RasterInfo, RasterReader, RasterWindow, ReadRequest,
};
use gdalviewer::render::{ColorMapping, DisplayMode};

// The public source files come from GDAL Autotest v3.11.0. Reference pixels and
// spatial fields were extracted with GDAL 3.12.2.
fn sample(name: &str) -> Result<RasterReader> {
    let directory = std::env::var_os("GDALVIEWER_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/validation/fixtures")
        });
    RasterReader::open(&directory.join(name))
}

fn contains_metadata(info: &RasterInfo, value: &str) -> bool {
    info.metadata.iter().any(|section| {
        section.name.contains(value)
            || section
                .items
                .iter()
                .any(|(key, text)| key.contains(value) || text.contains(value))
    })
}

fn read_pixels(
    reader: &mut RasterReader,
    origin: [u32; 2],
    size: [u32; 2],
    bands: &[usize],
) -> Result<Vec<Vec<f64>>> {
    let request = ReadRequest {
        window: RasterWindow {
            x: origin[0],
            y: origin[1],
            width: size[0],
            height: size[1],
        },
        width: size[0],
        height: size[1],
        bands: bands.to_vec(),
    };
    Ok(reader.read(&request)?.bands)
}

#[test]
#[ignore = "requires GDAL public samples"]
fn geotiff_matches_pixels_and_spatial_metadata() -> Result<()> {
    let mut dataset = sample("byte.tif")?;
    let info = dataset.info();
    assert_eq!((info.width, info.height, info.bands.len()), (20, 20, 1));
    assert!(contains_metadata(info, "26711"), "{:?}", info.metadata);
    for value in ["440720", "3751320", "AREA_OR_POINT", "INTERLEAVE"] {
        assert!(contains_metadata(info, value), "missing {value}");
    }
    assert_eq!(
        read_pixels(&mut dataset, [0, 0], [3, 2], &[0])?[0],
        [107., 123., 132., 115., 132., 107.]
    );

    let control_point = sample("byte_gcp.tif")?;
    assert!(contains_metadata(control_point.info(), "GCP"));
    assert!(contains_metadata(control_point.info(), "LOCAL_CS"));
    assert!(contains_metadata(
        control_point.info(),
        "byte_gcp.tif.aux.xml"
    ));
    Ok(())
}

#[test]
#[ignore = "requires a generated TIFF with GDAL XML metadata"]
fn geotiff_keeps_metadata_domains_and_band_attributes() -> Result<()> {
    let dataset = sample("metadata-domains.tif")?;
    let info = dataset.info();
    assert_eq!(info.bands[1].name, "Middle spectral band");
    for value in [
        "SENSOR_01",
        "GEOLOCATION",
        "PIXEL_STEP",
        "QUALITY",
        "REFERENCE_02",
        "4095",
        "0.25",
        "-17",
    ] {
        assert!(contains_metadata(info, value), "missing {value}");
    }
    Ok(())
}

#[test]
#[ignore = "requires GDAL public samples"]
fn geotiff_exposes_rgba_and_masks_float_nodata() -> Result<()> {
    let mut rgba = sample("rgba.tif")?;
    let roles: Vec<_> = rgba.info().bands.iter().map(|band| band.role).collect();
    assert_eq!(
        roles,
        [
            BandRole::Red,
            BandRole::Green,
            BandRole::Blue,
            BandRole::Alpha
        ]
    );
    let mapping = ColorMapping::for_mode(rgba.info(), DisplayMode::Original);
    let window = RasterWindow {
        x: 0,
        y: 0,
        width: 20,
        height: 20,
    };
    let pixels = rgba.read(&ReadRequest {
        window,
        width: 20,
        height: 20,
        bands: mapping.bands().to_vec(),
    })?;
    let opaque = pixels.bands[3]
        .iter()
        .position(|&alpha| alpha == 255.0)
        .unwrap();
    assert_eq!(pixels.bands[0][opaque], 255.0);
    let image = mapping.render(&pixels)?;
    assert_eq!(image[3], 0);
    assert!(image.chunks_exact(4).any(|pixel| pixel[3] == 255));

    let mut float = sample("nan32_nodata.tif")?;
    let channels = read_pixels(&mut float, [0, 0], [10, 10], &[0])?;
    assert_eq!(&channels[0][0..3], [50., 51., 52.]);
    assert!(channels[0].iter().any(|value| value.is_nan()));
    Ok(())
}

#[test]
#[ignore = "requires GDAL public samples"]
fn hfa_reads_across_compressed_tiles_and_finds_internal_overviews() -> Result<()> {
    let mut integer = sample("int.img")?;
    assert_eq!((integer.info().width, integer.info().height), (201, 201));
    assert!(contains_metadata(integer.info(), "7122712.5"));
    assert_eq!(integer.info().overviews.len(), 1);
    let pixels = read_pixels(&mut integer, [63, 63], [3, 2], &[0])?;
    assert_eq!(pixels[0], [41029., 41028., 41027., 41029., 41028., 41028.]);

    let mut float = sample("float.img")?;
    assert_eq!(float.info().overviews.len(), 1);
    let pixels = read_pixels(&mut float, [63, 63], [3, 2], &[0])?;
    assert!((pixels[0][0] - 41.029_109_955).abs() < 1e-6);
    assert!((pixels[0][5] - 41.028_182_983).abs() < 1e-6);

    let mut color = sample("i8u_c_i.img")?;
    assert_eq!(color.info().bands[0].role, BandRole::Palette);
    assert_eq!(
        read_pixels(&mut color, [63, 63], [3, 2], &[0])?[0],
        [36., 106., 110., 50., 46., 50.]
    );
    Ok(())
}

#[test]
#[ignore = "requires GDAL public samples with their associated files"]
fn hfa_reads_external_overviews_and_spill_files() -> Result<()> {
    let mut one_bit = sample("small1bit.img")?;
    assert_eq!(one_bit.info().overviews.len(), 1);
    assert!(contains_metadata(one_bit.info(), "small1bit.rrd"));
    assert_eq!(
        read_pixels(&mut one_bit, [63, 63], [3, 2], &[0])?[0],
        [1.; 6]
    );

    let overview = one_bit.read(&ReadRequest {
        window: RasterWindow {
            x: 0,
            y: 0,
            width: 300,
            height: 300,
        },
        width: 19,
        height: 19,
        bands: vec![0],
    })?;
    assert!(overview.bands[0].iter().any(|&sample| sample > 1.0));

    let mut spilled = sample("spill.img")?;
    assert_eq!((spilled.info().width, spilled.info().height), (10, 15));
    assert_eq!(spilled.info().overviews.len(), 1);
    for extension in ["ige", "rrd", "rde"] {
        assert!(contains_metadata(
            spilled.info(),
            &format!("spill.{extension}")
        ));
    }
    assert_eq!(
        read_pixels(&mut spilled, [0, 0], [3, 2], &[0])?[0],
        [107., 123., 132., 115., 132., 107.]
    );
    Ok(())
}

#[test]
#[ignore = "requires a generated three-band ENVI file"]
fn envi_reads_bands_in_the_requested_order() -> Result<()> {
    let mut dataset = sample("windowed-envi.img")?;
    assert_eq!(
        (
            dataset.info().width,
            dataset.info().height,
            dataset.info().bands.len()
        ),
        (16, 8, 3)
    );
    assert!(contains_metadata(dataset.info(), "windowed-envi.hdr"));
    let pixels = read_pixels(&mut dataset, [0, 0], [3, 2], &[2, 0, 1])?;
    assert_eq!(pixels[0], [256., 257., 258., 272., 273., 274.]);
    assert_eq!(pixels[1], [0., 1., 2., 16., 17., 18.]);
    assert_eq!(pixels[2], [128., 129., 130., 144., 145., 146.]);
    Ok(())
}

#[test]
#[ignore = "requires a generated ENVI raster and external TIFF overview"]
fn img_reads_an_external_tiff_pyramid() -> Result<()> {
    let mut dataset = sample("external-overview-envi.img")?;
    assert!(contains_metadata(
        dataset.info(),
        "external-overview-envi.img.ovr"
    ));
    assert_eq!(dataset.info().overviews.len(), 2);
    let pixels = dataset.read(&ReadRequest {
        window: RasterWindow {
            x: 0,
            y: 0,
            width: 16,
            height: 8,
        },
        width: 4,
        height: 2,
        bands: vec![2, 0],
    })?;
    assert_eq!(
        pixels.bands[0],
        [256., 260., 264., 268., 320., 324., 328., 332.]
    );
    assert!(pixels.bands[1][0].is_nan());
    assert_eq!(&pixels.bands[1][1..], [4., 8., 12., 64., 68., 72., 76.]);
    Ok(())
}

#[test]
#[ignore = "requires two generated sparse TIFF files with different overviews"]
fn preview_threshold_respects_real_tiff_overviews() -> Result<()> {
    let mut metadata_only = sample("large-metadata-only.tif")?;
    assert_eq!(metadata_only.info().file_size, PREVIEW_LIMIT + 1);
    assert!(!metadata_only.info().preview_allowed());
    assert!(read_pixels(&mut metadata_only, [0, 0], [1, 1], &[0]).is_err());

    let mut preview = sample("large-with-overviews.tif")?;
    assert_eq!(preview.info().file_size, PREVIEW_LIMIT + 1);
    assert!(preview.info().preview_allowed());
    assert_eq!(preview.info().overviews.len(), 2);
    let pixels = preview.read(&ReadRequest {
        window: RasterWindow {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        },
        width: 25,
        height: 25,
        bands: vec![0],
    })?;
    assert_eq!(pixels.bands[0].len(), 625);
    assert_eq!(pixels.bands[0][0], 107.);
    Ok(())
}
