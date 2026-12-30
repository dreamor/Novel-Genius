# 安全策略

Novel-Genius 是本地桌面应用与 CLI，不上传书稿、不连接网络服务。尽管如此，本地文件处理仍可能有安全影响（如路径穿越、覆盖用户文件、损坏数据）。我们认真对待安全问题。

## 支持版本

| 版本 | 是否支持安全修复 |
| --- | --- |
| `main` 分支 | ✅ 持续修复 |
| 最近 3 个 release tag | ✅ 修复 |
| 更早版本 | ❌ 不再修复 |

> 当前项目尚未发布正式版本（无 release tag），安全修复只在 `main` 分支进行。

## 报告漏洞

**请勿**通过公开 Issue、讨论或 Pull Request 报告安全问题。请使用 GitHub 私密渠道：

- **GitHub Security Advisories**（推荐）：仓库 Security 标签页 → 「Report a vulnerability」。

报告中请包含：

- 漏洞描述与影响（例如：越权修改正文、覆盖已有输出、读取本地任意路径）
- 复现步骤 / 概念验证（请使用自造样本，**不要附私人书稿**）
- 受影响版本或提交
- 你的姓名 / 联系方式（可选，用于致谢）

我们承诺 **48 小时内**确认收到，并在 **7 天内**给出修复时间线。

## 已知安全注意

- **源 TXT 只读**：没有修改原始 TXT 的路径；所有输出写入新目录并拒绝覆盖已有文件。
- **输出目录拒绝覆盖**：单本输出目录、批处理子目录、`.ngproj` 项目文件都使用 `persist_noclobber` / 独占创建，竞争窗口内也不会覆盖。
- **配置目录**：配置与恢复存档写入平台标准目录（macOS `~/Library/Application Support/novel-genius/`，Windows `%APPDATA%\novel-genius\`）；环境变量为空或相对路径时拒绝回退到工作目录写用户数据。
- **无法确定恢复存档配置目录** 的出现说明 `HOME`/`APPDATA` 不可用或不是绝对路径。
- **外部工具**：Kindle 转换调用用户自备的 Calibre `ebook-convert`，支持显式 `--converter` 路径与超时/取消；不会自动下载或执行未知二进制。
- **老工具导入**：`custreg`/`remove`/`easyPub config.xml` 规则与词典导入默认禁用，显式传入即授权；仅读取用户本地文件，不内置分发。
- **GPUI 补丁**：`gpui-probe/vendor/` 仅包含 Apache-2.0 的补丁副本，不得混入 Arke 主程序的 AGPL 代码（见 [第三方声明](THIRD_PARTY_NOTICES.md)）。
- **不上传私人内容**：`reference/`、`target/`、恢复存档、私人书稿不纳入提交；提交 Issue 或 PR 时请不要附私人书稿或可恢复内容。
