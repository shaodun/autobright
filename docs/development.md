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
  config.rs        配置模型、读写与单元测试
docs/
  architecture.md  技术设计
  development.md   开发约定
  product.md       产品范围与路线图
```

## 手工验收

1. 单显示器启动，确认托盘菜单显示设备名和当前亮度。
2. 选择单显示器亮度档位，确认亮度变化且配置文件更新。
3. 退出并重启，确认保存值被恢复。
4. 接入第二台支持 DDC/CI 的显示器，确认菜单在 5 秒内更新。
5. 分别调整两台显示器，再执行“立即应用已保存亮度”。
6. 使用“全部显示器”档位，确认所有可控设备同步变化。
7. 关闭自动应用后重启，确认不会主动覆盖系统当前亮度。

不要在无人观察的远程环境中运行真实亮度集成测试；亮度写入属于硬件可见行为，当前自动化测试只覆盖配置层。

## 发布建议

当前仓库产出便携的单个 EXE。正式发布前建议补充：

- 固定图标资源和 EXE 版本信息
- Windows 代码签名
- GitHub Actions 或其他 CI 的 Windows 构建
- 安装包以及“开机启动”选项
