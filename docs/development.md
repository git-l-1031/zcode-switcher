# 开发说明

GitHub 发布目录仅保留公开部分源码、功能入口和产品说明；无感切换与悬浮窗核心模块不公开，不能直接据此构建完整应用。以下命令适用于包含全部私有模块的本地开发目录。

## 安装依赖

```powershell
npm install
```

## 启动开发模式

```powershell
npm run tauri dev
```

## 构建前端

```powershell
npm run build
```

## 运行回归测试

```powershell
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
```

前端回归测试使用模拟 Tauri 接口；Rust 测试不会读取真实登录资料或启动/关闭 ZCode。

Windows 可显式运行本机 v2 凭据兼容性检查：

```powershell
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib local_v2_credentials -- --ignored
```

这项默认跳过的检查会读取当前登录资料和系统凭据库，在 `src-tauri/target/capture-test-*` 临时目录验证保存与导出、导入往返，并清理临时目录；不会改写真实凭据或账号列表。

OAuth 默认不启用。仅在供应商给 Switcher 批准独立客户端、回调 `zcode-switcher://oauth/callback` 和 PKCE 之后，才可在构建时配置 `ZCODE_SWITCHER_OAUTH_CLIENT_ID` 并验证联调。不要注册 `zcode://` 或复用 ZCode 的客户端身份。

## 构建 Windows 安装包

```powershell
npm run tauri build
```

## 构建 macOS 安装包

macOS DMG 必须在 Mac 或 GitHub macOS Runner 中构建：

```bash
npm ci
npm run tauri build -- \
  --target aarch64-apple-darwin \
  --bundles dmg \
  --config src-tauri/tauri.macos.conf.json
```

GitHub Actions 入口为 `.github/workflows/build-macos.yml`。构建产物位于
`src-tauri/target/aarch64-apple-darwin/release/bundle/dmg/`，详细说明见
`docs/macos.md`。

## 本地目录约定

- 源码修改、依赖安装、构建和测试应在开发目录进行。
- GitHub 发布目录只保留准备提交的干净文件，不放 `node_modules`、`dist`、`src-tauri/target`、安装包、日志和临时截图。
