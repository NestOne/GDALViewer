"""Prepare the Windows reference fixtures outside the source tree."""

import ctypes
import msvcrt
import shutil
import urllib.request
from ctypes import wintypes
from pathlib import Path

import numpy as np
import rasterio
from rasterio.enums import Resampling
from rasterio.transform import from_origin

ROOT = "https://raw.githubusercontent.com/OSGeo/gdal/v3.11.0/autotest/"
FIXTURES = Path(__file__).resolve().parents[1] / "target" / "validation" / "fixtures"


def download(source, names):
    for name in names:
        destination = FIXTURES / name
        if destination.is_file():
            continue
        with urllib.request.urlopen(f"{ROOT}{source}/{name}", timeout=60) as response:
            destination.write_bytes(response.read())


def sparse_copy(source, name):
    destination = FIXTURES / name
    shutil.copyfile(source, destination)
    with destination.open("r+b") as stream:
        control = ctypes.WinDLL("kernel32", use_last_error=True).DeviceIoControl
        control.argtypes = [
            wintypes.HANDLE, wintypes.DWORD, wintypes.LPVOID, wintypes.DWORD,
            wintypes.LPVOID, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD),
            wintypes.LPVOID,
        ]
        control.restype = wintypes.BOOL
        returned = wintypes.DWORD()
        set_sparse = 0x900C4
        if not control(msvcrt.get_osfhandle(stream.fileno()), set_sparse,
                       None, 0, None, 0, ctypes.byref(returned), None):
            raise ctypes.WinError(ctypes.get_last_error())
        stream.truncate(1_073_741_825)


def main():
    FIXTURES.mkdir(parents=True, exist_ok=True)
    download("gcore/data", ["byte.tif", "utmsmall.tif", "byte_gcp.tif",
                            "byte_gcp.tif.aux.xml", "rgba.tif", "nan32_nodata.tif"])
    download("gdrivers/data/hfa", ["int.img", "float.img", "i8u_c_i.img", "small1bit.img",
                                   "small1bit.rrd", "spill.img", "spill.ige", "spill.rrd",
                                   "spill.rde"])

    overview_tiff = FIXTURES / "byte-overviews.tif"
    shutil.copyfile(FIXTURES / "utmsmall.tif", overview_tiff)
    with rasterio.open(overview_tiff, "r+") as dataset:
        dataset.build_overviews([2, 4], Resampling.nearest)
    sparse_copy(overview_tiff, "large-with-overviews.tif")
    sparse_copy(FIXTURES / "byte.tif", "large-metadata-only.tif")

    values = np.arange(3 * 8 * 16, dtype=np.uint16).reshape(3, 8, 16)
    external = FIXTURES / "external-overview-envi.img"
    for image, nodata in [(FIXTURES / "windowed-envi.img", None), (external, 0)]:
        with rasterio.open(image, "w", driver="ENVI", width=16, height=8, count=3,
                           dtype="uint16", crs="EPSG:4326", nodata=nodata,
                           transform=from_origin(10, 40, 0.1, 0.1), interleave="bil") as dataset:
            dataset.write(values)
    with rasterio.open(external, "r+") as dataset:
        dataset.build_overviews([2, 4], Resampling.nearest)

    with rasterio.open(FIXTURES / "metadata-domains.tif", "w", driver="GTiff", width=8,
                       height=8, count=3, dtype="uint16", crs="EPSG:4326",
                       transform=from_origin(10, 40, 0.1, 0.1), nodata=4095) as dataset:
        dataset.write(np.arange(3 * 8 * 8, dtype=np.uint16).reshape(3, 8, 8))
        dataset.update_tags(SENSOR="SENSOR_01")
        dataset.update_tags(ns="GEOLOCATION", PIXEL_STEP="2", LINE_STEP="2")
        dataset.update_tags(2, ns="QUALITY", CALIBRATION="REFERENCE_02")
        dataset.set_band_description(2, "Middle spectral band")
        dataset.scales = (1, 0.25, 1)
        dataset.offsets = (0, -17, 0)
    print(FIXTURES)


if __name__ == "__main__":
    main()
