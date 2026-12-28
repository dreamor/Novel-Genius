#!/usr/bin/env bash
# EPUBCheck 结构校验：用自造样本生成 EPUB2/EPUB3，跑 W3C EPUBCheck，要求零错误。
# 用法：bash scripts/epubcheck.sh
# 依赖：
#   - EPUBCheck jar：环境变量 NOVEL_GENIUS_EPUBCHECK_JAR，或 target/tools/epubcheck-5.4.0/epubcheck.jar
#     （下载：https://github.com/w3c/epubcheck/releases/download/v5.4.0/epubcheck-5.4.0.zip）
#   - Java 11+：环境变量 JAVA_HOME/bin/java，或 /opt/homebrew/opt/openjdk/bin/java，或 PATH 上的 java
# 仅使用自造样本，不读取 reference/ 下的实书；实书校验请显式传路径给 jar。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

JAR="${NOVEL_GENIUS_EPUBCHECK_JAR:-target/tools/epubcheck-5.4.0/epubcheck.jar}"
if [[ ! -f "$JAR" ]]; then
  echo "错误：未找到 EPUBCheck jar（$JAR）。" >&2
  echo "请设置 NOVEL_GENIUS_EPUBCHECK_JAR 或解压到 target/tools/epubcheck-5.4.0/。" >&2
  exit 1
fi

if [[ -n "${JAVA_HOME:-}" && -x "$JAVA_HOME/bin/java" ]]; then
  JAVA="$JAVA_HOME/bin/java"
elif [[ -x /opt/homebrew/opt/openjdk/bin/java ]]; then
  JAVA=/opt/homebrew/opt/openjdk/bin/java
else
  JAVA="$(command -v java || true)"
fi
if [[ -z "$JAVA" ]]; then
  echo "错误：未找到 java（需 11+）。请安装 JDK 或设置 JAVA_HOME。" >&2
  exit 1
fi

echo "==> 构建 ng-book（release）…"
cargo build --release -p novel-genius-core --bin ng-book
NG_BOOK="target/release/ng-book"

WORK="target/epubcheck-run"
rm -rf "$WORK"
mkdir -p "$WORK"
SAMPLE="$WORK/sample.txt"
cat > "$SAMPLE" <<'EOF'
第1章 起点
这是自造样本的第一章正文，仅用于校验导出结构。
甲乙丙丁，戊己庚辛。

第2章 转折
第二章正文，包含标点与短句。
壬癸子丑，寅卯辰巳。

第3章 收束
第三章正文，结束全篇。
午未申酉，戌亥圆满。
EOF

fail=0
for variant in epub2 epub3; do
  out="$WORK/$variant"
  extra=()
  [[ "$variant" == epub3 ]] && extra+=(--epub3)
  echo "==> 导出 $variant …"
  "$NG_BOOK" "$SAMPLE" "$out" --format epub ${extra[@]+"${extra[@]}"} --title 校验样本 --author 自造 >/dev/null
  echo "==> EPUBCheck $variant …"
  if "$JAVA" -jar "$JAR" "$out/book.epub"; then
    echo "    $variant 通过"
  else
    echo "    $variant 失败" >&2
    fail=1
  fi
done

if [[ "$fail" -ne 0 ]]; then
  echo "EPUBCheck 存在错误。" >&2
  exit 1
fi
echo "==> EPUB2/EPUB3 均零错误。"
