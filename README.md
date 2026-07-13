# AutoBright

AutoBright 是一个轻量的 Windows 托盘亮度工具。它可以识别单显示器或多显示器环境，分别调节并保存每台显示器的亮度，在程序启动或显示器重新接入时自动恢复已保存值。

## 已实现功能

- Windows 系统托盘常驻，无主窗口
- 右键菜单展示当前可调节的显示器及亮度
- 单台显示器按 0%–100%（每 10% 一档）手动调节
- 一键同步调节全部显示器
- 调整后立即保存每台显示器的亮度
- 手动保存所有显示器当前亮度
- 启动时自动应用已保存亮度
- 每 5 秒检查显示器拓扑，接入新显示器后自动应用其历史亮度
- 同时支持 Windows 内置屏亮度接口和支持 DDC/CI 的外接显示器

## 快速开始

要求：Windows 10/11，以及 Rust 1.85 或更高版本。

```powershell
cargo run
```

启动后，任务栏通知区域会出现太阳图标。右键图标即可调整亮度或退出。

构建发行版本：

```powershell
cargo build --release
```

产物位于 `target\release\autobright.exe`。发行构建使用 Windows GUI 子系统，因此不会额外显示控制台窗口。

## 配置

配置会自动保存在：

```text
%APPDATA%\xyz\AutoBright\config\config.toml
```

示例：

```toml
version = 1
apply_on_start = true

[monitors."DISPLAY_DEVICE_PATH"]
name = "DELL U2720Q"
brightness = 65
```

一般不需要手动编辑配置。托盘菜单中的亮度操作会自动保存。

## 外接显示器说明

外接显示器需要在显示器设置中启用 DDC/CI。部分显示器、扩展坞、转接器或显卡驱动不完整支持 DDC/CI；这类设备可能不会出现，或无法读取/写入亮度。内置屏使用 Windows 显示驱动接口，不依赖 DDC/CI。

## 文档

- [架构设计](docs/architecture.md)
- [开发与测试](docs/development.md)
- [产品范围与路线图](docs/product.md)

## License

[MIT](LICENSE)
