<h1 align="center">ZCode Switcher</h1>

<div align="center">

**简体中文** | [English](README.en.md)

<br />

<img src="https://raw.githubusercontent.com/git-l-1031/zcode-switcher/main/src/assets/zcode-logo.png" alt="ZCode Switcher Logo" width="132" />

<p><strong>ZCode 账号管理与无感切换桌面工具</strong></p>
<p>本地账号库 · 额度显示 · 自动切换 · 胶囊悬浮窗 · 应用内更新</p>

[![Release](https://img.shields.io/github/v/release/git-l-1031/zcode-switcher?style=flat-square)](https://github.com/git-l-1031/zcode-switcher/releases)
[![Downloads](https://img.shields.io/github/downloads/git-l-1031/zcode-switcher/total?style=flat-square)](https://github.com/git-l-1031/zcode-switcher/releases)
[![Last Commit](https://img.shields.io/github/last-commit/git-l-1031/zcode-switcher?style=flat-square)](https://github.com/git-l-1031/zcode-switcher/commits/main)
[![Windows](https://img.shields.io/badge/Windows-10%2B-0078D4?style=flat-square&logo=windows&logoColor=white)](https://github.com/git-l-1031/zcode-switcher/releases)
[![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-000000?style=flat-square&logo=apple&logoColor=white)](https://github.com/git-l-1031/zcode-switcher/releases)
[![Tauri](https://img.shields.io/badge/Tauri-2.x-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![React](https://img.shields.io/badge/React-19-61DAFB?style=flat-square&logo=react&logoColor=222)](https://react.dev/)

[下载最新版](https://github.com/git-l-1031/zcode-switcher/releases) · [使用说明](docs/usage.md) · [更新日志](docs/changelog.md)

</div>

---

## 简介

ZCode Switcher 用于本地保存和管理受支持的 ZCode 账号档案，提供额度显示、账号切换和按模型低额度自动切换。未设置模型时默认使用 GLM-5.4。

Windows 支持读取 ZCode 4.0 的系统凭据库加密登录资料及新版国内登录标识。系统凭据密钥仅在本机读取；遇到尚不支持的格式提示时，请在 ZCode 内管理该账号。

所有账号档案保存在本机，不上传到第三方服务器。

## 功能

| 功能 | 说明 |
| --- | --- |
| 本地账号管理 | 保存、重命名、删除、批量删除多个账号 |
| JSON 导入导出 | 方便备份、迁移账号档案 |
| 尝试无感切换 | 为受支持的档案同步本地配置；是否已生效以 ZCode 显示为准 |
| 额度显示 | 显示额度、订阅状态和刷新结果 |
| 按模型自动切换 | 选定模型额度低于阈值时，切到同模型剩余额度更高的账号 |
| 胶囊悬浮窗 | 显示选定模型的账号池统计，并支持调整大小 |
| 定时刷新 | 支持按分钟自动刷新额度，关闭后保留最近额度信息 |
| 多语言界面 | 支持中文、英文、俄文 |
| 应用内更新 | 检测新版、显示更新内容、下载并安装 |

## 下载

请到 [Releases](https://github.com/git-l-1031/zcode-switcher/releases) 下载对应平台安装包：

- Windows x64：`ZCode.Switcher_x.x.x_x64-setup.exe`
- macOS Apple Silicon 内测版：`ZCode.Switcher_x.x.x_aarch64.dmg`

macOS 安装包尚未完成 Apple Developer ID 公证，首次打开可能需要在“系统设置 → 隐私与安全”中手动允许。

## 使用流程

1. 先在 ZCode 中正常登录一个账号。
2. 打开 ZCode Switcher，点击“保存当前账号”，把当前登录态保存到本地账号库。
3. 如需添加更多账号，可以在受支持的 ZCode 版本中切换登录后保存，也可以导入相容的 JSON / ZIP 备份。
4. 账号保存后，会在列表中显示昵称、订阅到期时间、额度进度条和刷新状态。
5. 点击账号卡片的切换按钮，写入目标账号配置。请在 ZCode 确认是否成功切换，必要时重启。
6. 可在设置开启低额度自动切换，选择 GLM-5.4、GLM-5.3、GLM-5.3-Flash 或套餐实际返回的模型。只有拿到对应额度才会自动切换。
7. 如需常驻查看账号池状态，可开启胶囊悬浮窗模式，把额度统计放在桌面角落。

## 截图

### 主界面

<p align="center">
  <img src="docs/images/readme-main-window.png" alt="主界面" width="620" />
</p>

### 添加账号

<p align="center">
  <img src="docs/images/add-account.png" alt="添加账号" width="420" />
</p>

### 无感切换

尝试在不重启 ZCode 的情况下同步旧版账号配置，是否生效请在 ZCode 确认。

<p align="center">
  <img src="docs/images/no-restart-switch.png" alt="无感切换" width="260" />
</p>

### 胶囊悬浮窗

<p align="center">
  <img src="docs/images/floating-window.png" alt="胶囊悬浮窗" width="320" />
</p>

## 文档

- [使用说明](docs/usage.md)
- [更新日志](docs/changelog.md)
- [开发说明](docs/development.md)
- [发布说明](docs/release.md)

## 提示

导出的 JSON 和本地账号档案包含敏感信息，请妥善保存，不要上传到公开位置。

## 免责声明

本工具是第三方辅助工具，与 ZCode / Z.ai 官方无关。请遵守相关平台规则，并自行承担账号使用风险。
