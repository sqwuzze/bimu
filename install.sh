#!/bin/sh
# Установка bimu: скачивает готовый статический бинарник в ~/.local/bin.
#
# Использование:
#   curl -fsSL https://raw.githubusercontent.com/sqwuzze/bimu/main/install.sh | sh
# или локально:
#   sh install.sh [каталог]    # по умолчанию ~/.local/bin
set -eu

REPO="sqwuzze/bimu"
ASSET="bimu-x86_64-linux"
DEST="${1:-$HOME/.local/bin}"

case "$(uname -m)" in
  x86_64) ;;
  *)
    echo "ошибка: сборки для $(uname -m) пока нет (доступна x86_64)" >&2
    exit 1
    ;;
esac

URL="https://github.com/$REPO/releases/latest/download/$ASSET"

if command -v curl >/dev/null 2>&1; then
  :
elif command -v wget >/dev/null 2>&1; then
  :
else
  echo "ошибка: нужен curl или wget" >&2
  exit 1
fi

mkdir -p "$DEST"

if command -v curl >/dev/null 2>&1; then
  curl -fsSL "$URL" -o "$DEST/bimu.tmp"
else
  wget -qO "$DEST/bimu.tmp" "$URL"
fi

mv "$DEST/bimu.tmp" "$DEST/bimu"
chmod +x "$DEST/bimu"

# Проверка, что бинарник запускается
"$DEST/bimu" -h >/dev/null 2>&1 || {
  echo "ошибка: бинарник скачан, но не запускается" >&2
  exit 1
}

echo "bimu установлен: $DEST/bimu"
case ":$PATH:" in
  *":$DEST:"*)
    echo "готово: наберите bimu в любом каталоге"
    ;;
  *)
    echo ""
    echo "замечание: добавьте $DEST в PATH:"
    echo "  echo 'export PATH=\"$DEST:\$PATH\"' >> ~/.bashrc"
    ;;
esac