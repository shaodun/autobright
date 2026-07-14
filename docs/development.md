# 开发与测试

## 环境

- Windows 10/11
- Rust stable 1.85+
- 外接屏测试需要显示器启用 DDC/CI

首次拉取后执行：

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

格式检查：

```powershell
cargo fmt --all -- --check
```

## 目录

```text
src/
  main.rs          入口和 Windows GUI 子系统设置
  windows_app.rs   托盘、消息循环和亮度动作
  windows_app/
    popup.rs       原生 Win32 弹出面板、滑块和合并开关
  config.rs        配置模型、读写与单元测试
resources/
  app-icon.png     透明应用图标源文件
  app-icon.ico     嵌入 EXE 的多尺寸 Windows 图标
  tray-icon.rgba   托盘使用的 32×32 RGBA 数据
docs/
  architecture.md  技术设计
  development.md   开发约定
  product.md       产品范围与路线图
```

## 手工验收

1. 单显示器启动，确认托盘菜单显示设备名和当前亮度。
2. 左键双击托盘图标，确认弹出面板列出所有显示器。
3. 拖动单显示器滑块，确认亮度连续变化且释放后配置文件更新。
4. 勾选“合并所有显示器”，确认拖动任意滑块时其余滑块同步移动，并同步控制所有屏幕。
5. 退出并重启，确认亮度和合并开关被恢复。
6. 接入第二台支持 DDC/CI 的显示器，确认菜单和面板在 5 秒内更新。
7. 分别调整两台显示器，再执行“立即应用已保存亮度”。
8. 关闭自动应用后重启，确认不会主动覆盖系统当前亮度。
9. 开启自动应用并保存亮度，分别测试电脑睡眠唤醒和系统关闭屏幕后重新点亮；确认显示器在 15 秒内恢复保存值。
10. 关闭自动应用后重复唤醒测试，确认 AutoBright 不会覆盖当前亮度。

不要在无人观察的远程环境中运行真实亮度集成测试；亮度写入属于硬件可见行为，当前自动化测试只覆盖配置层。

## 发布建议

当前仓库产出便携的单个 EXE。正式发布前建议补充：

- Windows 代码签名
- GitHub Actions 或其他 CI 的 Windows 构建
- 安装包以及“开机启动”选项
