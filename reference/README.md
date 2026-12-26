# reference/ —— 老工具实物兼容基准（本地，不入库）

本目录放 txtFormat / EasyPub 的**真实文件**，作为「逐字节兼容」的唯一真源。
除本 README 外，本目录内容已被 `.gitignore` 排除（闭源第三方资产 + 可能含版权文本，不上传）。

> 两款软件均仅有 Windows 版。配置/css/帮助文档是普通文件，可直接从 Windows 拷到此处给我解析；
> 「跑老工具生成对照输出」这一步在 Windows 侧做，把产物（EPUB/MOBI/清洗后 TXT）拷回来即可。

## 请提供（按优先级）

### A. txtFormat（规则语法真源 —— M1 必需）
- [ ] `custreg.txt`（自定义正则合集，约 2 KB，GB18030/GBK）
- [ ] `remove.txt`（广告/错词批量删除表，约 41 KB，GB18030/GBK）
- [ ] `关于 txtFormat (正则表达式).txt`（约 32 KB，规则语法/标志位说明）
- [ ] `自定义正则合集功能介绍.txt`
- [ ] 软件自带的「常用正则表达式」预设列表（截图或导出文本均可）
- [ ] `txtFormat.exe` 本体（如需我在 Windows 侧跑黑盒差分；可选）

### B. EasyPub（分章/排版/MOBI 真源 —— M3 必需）
- [ ] `config.xml`（含 `FullReg`/`AdditionalReg`/`MyRegExp` 分章正则、版式参数）
- [ ] `ereaders.xml`（阅读器配置）
- [ ] `css/` 整个目录（样式模板）
- [ ] `bin/kindlegen_v2.9.exe`（MOBI 桥接器本体，确认版本与输出格式）
- [ ] `CHANGELOG.txt`（版本行为差异）
- [ ] **一份对照样本**：同一个 TXT 输入 → EasyPub 产出的 `.epub` 和 `.mobi`（各一份）
      （用于对齐分章、目录、封面、字体子集化、MOBI 内部结构）

### C. 黑盒差分样本（M1/M3 验收）
- [ ] 3–5 个典型「脏」TXT（硬回车断行 / 引号内换行 / 缺章号 / 广告水印 / 全半角混杂 / 简繁混杂）
- [ ] 每个脏样本经 txtFormat 同规则清洗后的输出 TXT
- [ ] 说明每个样本用了哪套规则/预设

## 放置建议
```
reference/
├── txtformat/   # A 组文件
├── easypub/     # B 组文件（含 css/、bin/）
└── samples/     # C 组：dirty/ 与 cleaned/ 成对
```

拿到 A 组即可开始 M1 的规则导入器与语法对齐；拿到 B 组即可开始 M3 的分章/EPUB/MOBI 逐字节对齐。