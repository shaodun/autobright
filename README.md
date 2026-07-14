# AutoBright

AutoBright 是一个轻量的 Windows 托盘亮度工具。它可以识别单显示器或多显示器环境，分别调节并保存每台显示器的亮度，在程序启动或显示器重新接入时自动恢复已保存值。

## 已实现功能

- Windows 系统托盘常驻，无主窗口
- EXE 与托盘使用统一的 AutoBright 应用图标
- 双击托盘图标弹出亮度控制面板
- 单击托盘图标执行与菜单“刷新显示器”相同的操作
- 每台显示器提供 0%–100%、精度 1% 的连续滑块
- “合并所有显示器”模式联动全部滑块，同步控制所有屏幕
- 右键菜单展示当前可调节的显示器及亮度
- 单台显示器按 0%–100%（每 10% 一档）手动调节
- 一键同步调节全部显示器
- 调整后立即保存每台显示器的亮度
- 手动保存所有显示器当前亮度
- 启动、电脑唤醒或屏幕重新点亮时自动应用已保存亮度
- 唤醒后按 1、3、8、15 秒重试，兼容恢复较慢的 DDC/CI 显示器
- 每 5 秒检查显示器拓扑，接入新显示器后自动应用其历史亮度
- 每 5 秒检测显示器从断电不可读恢复为可读，兼容物理电源键重新开机
- 同时支持 Windows 内置屏亮度接口和支持 DDC/CI 的外接显示器

## 快速开始

要求：Windows 10/11，以及 Rust 1.85 或更高版本。

```powershell
cargo run
```

启动后，任务栏通知区域会出现 AutoBright 图标：

- 左键单击：执行“刷新显示器”，按自动应用设置恢复保存值并重新枚举显示器。
- 左键双击：打开或收起连续亮度控制面板。
- 右键：打开档位调节、自动恢复、刷新和退出菜单。
- 勾选“合并所有显示器”：保留每台显示器的滑块；拖动任意一条时，其他滑块与全部显示器同步调整。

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
merge_displays = false

[monitors."DISPLAY_DEVICE_PATH"]
name = "DELL U2720Q"
brightness = 65
```

一般不需要手动编辑配置。托盘菜单中的亮度操作会自动保存。

`merge_displays` 只控制 AutoBright 是否联动多台显示器的亮度滑块，不会改变 Windows 的“扩展/复制显示器”设置。

## 外接显示器说明

外接显示器需要在显示器设置中启用 DDC/CI。部分显示器、扩展坞、转接器或显卡驱动不完整支持 DDC/CI；这类设备可能不会出现，或无法读取/写入亮度。内置屏使用 Windows 显示驱动接口，不依赖 DDC/CI。

## 文档

- [架构设计](docs/architecture.md)
- [开发与测试](docs/development.md)
- [产品范围与路线图](docs/product.md)

## License

[MIT](LICENSE)
