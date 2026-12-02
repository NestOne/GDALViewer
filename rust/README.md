# N's Raster Viewer

Windows x64 和 Linux x86-64 栅格影像查看器。Windows 版运行 `NsRasterViewer.exe`，Linux 版运行 `NsRasterViewer`。可通过窗口打开影像，也可将文件路径作为第一个命令行参数。

- 只读打开 TIFF、GeoTIFF 与 IMG。IMG 根据文件内容识别 ERDAS Imagine HFA 或 ENVI，关联文件需和主文件一起保留。
- 左栏优先显示栅格元数据，默认展开可用的坐标参考系和仿射变换。右栏显示影像和波段预览控件。
- 工具栏可切换深色或浅色，以及简体中文、英语、日语、法语、俄语、葡萄牙语和阿拉伯语。阿拉伯语界面从右向左排布。每次启动会恢复该用户最近选择的色调和语言。
- 支持原始配色、RGB 波段合成和单波段灰度显示。RGB 选择器同排，列表显示栅格提供的波段别名或名称。整数高位深及浮点波段自动拉伸，NoData 像元透明。
- 打开时自动适合窗口，滚轮缩放，拖拽平移。`Ctrl+O` 打开文件，`F` 恢复适屏。
- 已有金字塔可用于预览。无可用金字塔且文件超过 1,073,741,824 字节时，仅显示元数据。
- 信息区显示源数据可读取的空间参考、像元大小、角点、关联文件、控制点、波段与元数据域。每个章节标题旁的复制图标可复制整节。
- 工具栏的「导出元数据」可选择输出目录，将全部章节保存为 UTF-8 TXT。以 `scene.tif` 为例，文件名为 `scene.meta.txt`，重名时依次用 `scene.meta_2.txt`、`scene.meta_3.txt`。
- 影像预览底栏提供适合窗口和读取测速，测速结果紧贴按钮。采样窗口从栅格左上角开始，宽和高各约占整幅的三分之一。

公开测试覆盖了 HFA 压缩块、内部和 `.rrd` 金字塔、`.ige` 和 `.rde` 关联文件，以及 ENVI 的外置 `.ovr`。业务 IMG 将用代表性文件继续验收。HFA 压缩 Float64、压缩复数和旧式 `.aux` 代理金字塔存在读取限制。原生非线性 HFA 地理参照会保留可读的源参数，控制点或变换值取决于源文件记录形式。

## 构建与验证

### Windows x64

在本目录使用 Rust 1.95、Windows MSVC x64 构建工具和 Windows SDK 完成构建与测试。

```powershell
rtk cargo build --locked --release --target 'x86_64-pc-windows-msvc'
rtk cargo test --locked --target 'x86_64-pc-windows-msvc'
```

公开样本测试使用 [GDAL Autotest](https://github.com/OSGeo/gdal/tree/v3.11.0/autotest)。需在验证用的 Python 环境安装 `rasterio`。样本及两个 NTFS 稀疏测试文件写入 `target/validation/fixtures`。应用运行时使用 Rust 读取库。

```powershell
rtk proxy python 'tests/prepare_samples.py'
rtk cargo test --locked --target 'x86_64-pc-windows-msvc' --test public_samples -- --ignored
```

`GDALVIEWER_FIXTURES` 可指定已有的验证数据目录。应用内嵌了 [Noto Sans SC](https://github.com/google/fonts/tree/main/ofl/notosanssc)、[Noto Sans JP](https://github.com/google/fonts/tree/main/ofl/notosansjp) 和 [Noto Sans Arabic](https://github.com/google/fonts/tree/main/ofl/notosansarabic) 的备用字体，授权见 `assets` 中相应的 `OFL` 文件。

### Linux x86-64

在 Linux x86-64 上使用 Rust 1.95 和系统 C 链接器构建。

```sh
cargo build --locked --release --target x86_64-unknown-linux-gnu
./target/x86_64-unknown-linux-gnu/release/NsRasterViewer '/path/to/image.tif'
```

本次构建的二进制需要 glibc 2.30 或以上，以及带 OpenGL 驱动的 X11 或 Wayland 图形会话。文件选择对话框使用 XDG Desktop Portal，调用失败时尝试 Zenity。语言和主题保存在 `$XDG_CONFIG_HOME/ns-raster-viewer`，未设置该变量时使用 `~/.config/ns-raster-viewer`。
