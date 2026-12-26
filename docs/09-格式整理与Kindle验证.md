# 09 格式整理与 Kindle 验证

本轮接续 [07 正确性审查](07-正确性审查与回归验证.md)。下列能力是核心库及命令行探针，不是完整编辑器。Windows 老工具实测流程见 [08](08-Windows黑盒对照操作.md)。命令从仓库根目录运行。

## 格式整理：预览在前，确认后应用

`crates/core/src/preset/format.rs` 的 `FormatOptions` 默认不启用任何修改。`preview` 返回只读结果和相对原文的 UTF-8 字节编辑；`confirm_apply` 校验当前文字并记为一条增量事务。支持 LF、CRLF 及二者混用；孤立 CR 先在导入层处理。

| 选项 | 当前原生策略（不是老工具实测默认值） |
| --- | --- |
| `trim_trailing` | 清除行末 Tab、全角与半角空格；空白行仍保留换行 |
| `split_sentences` | 遇中文句号可分段，保留紧跟其后的闭引号，不在行尾额外插入换行 |
| `punctuation` | 可选择中式或 ASCII；只处理句点、问叹号、冒号、分号和圆括号。保留英文与数字上下文、HTTP(S) 地址及连续点号等例外 |
| `compact_han` | 仅压缩汉字之间的水平空白，保留英文和标题间隔 |
| `join_after` | 仅上一行去首尾空白后字符数严格超过阈值、相邻两侧为汉字时建议接行；不跨空白行或识别到的标题 |
| `decode_han` | 仅解码带分号、十进制、合法汉字范围的实体；不解码 HTML 标签、控制符、代理值 |
| `indent` | 正文保持原样、顶格或使用指定空格/Tab；标题用启发式保护，不能代替人工分章 |

上述选项覆盖文档 05 §2.4 中的部分整理行为。广告字典仍用独立候选预览，屏蔽码、拼音还原和未经确认的错词对应关系不自动执行。标题识别、硬回车阈值、标点细则与步骤顺序仍需对照，不能把本项目输出当作旧版标准。

```sh
cargo run --locked --example format_preview
cargo run --locked --release --example format_preview -- reference/*.txt
```

第二条要求根样书只有一个匹配路径；也可传入单个指定文件。示例开启去尾空白、半角转中式、汉字间空白、十进制汉字实体四项。传入文件时只打印计数，在内存确认、撤销、重做，不覆盖文件。本机 macOS Release 单次观测：12,251,070 字节、1,659 处候选、预览约 54 ms。计时不含读盘、解码、确认与撤销；不是 20 条正则组合性能验收，也不意味着所有候选都应接受。

## Kindle：先核验内容，再试转换

```sh
cargo run --locked --example kindle_check -- reference/*.mobi reference/*.azw3
```

`kindle::inspect` 只读检查单目录 BOOKMOBI，核对目录偏移、记录范围、头版本及 EXTH 121、BOUNDARY 和下一头的一致性。可区分旧版家族、单 KF8、双格式，不凭后缀判断。已有两个样本均为 `Dual`，8,254 条记录，首头 v6，分隔记录 4257，KF8 头 4258。结构通过不表示正文、资源或目录可读。

```sh
cargo run --locked --example kindle_smoke -- reference/kindle-smoke
# 最后也可以指定已安装的可信 ebook-convert 可执行文件路径：
# cargo run --locked --example kindle_smoke -- reference/kindle-run02 /path/to/ebook-convert
```

该实验只使用内置两章中文 HTML，先检查本机 Calibre `ebook-convert --version`，再在新目录中分别请求 `both`、`old` 与 `.azw3` 输出，逐个按容器校验，不覆盖已有目录。macOS 查找标准应用路径后回退到 PATH，Windows 可显式传入 `ebook-convert.exe`。**本机未找到转换器，只验证了参数构造和缺失时的失败路径，没有生成新书。** 暂不依据 EasyPub 配置字段臆测 kindlegen 参数，不内置其二进制。

转出后还需验证两章正文不缺字、目录与章间跳转、封面和中文字体；HTML 技术探针不等于已完成 EPUB → Kindle 产品流程。

## 测试

```sh
cargo test --locked --workspace --all-targets
cargo test --locked --test local_reference -- --ignored --nocapture
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
```

`--all-targets` 包括对照工具和转换参数单测。第二条是依赖本地用户样本的独立回归。Windows `actual/` 缺件和 Calibre 未安装会使相关命令以非零状态退出，不能把缺件计为通过。
