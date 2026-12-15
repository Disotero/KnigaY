#!/usr/bin/env python3
"""Генерирует src-tauri/icons/icon.ico из канонического исходника.

Канонический исходник иконки — только src-tauri/icons/knigay.png
(256×256 RGBA; он же используется в README и во фронтенде). ICO собирается
из настоящих изображений всех размеров 16–256 (PNG-записи внутри ICO),
никакого масштабирования через GetHicon. CI проверяет структуру файла
(шаг «Validate Windows app icon structure») и не пересобирает иконку.

Запуск: python tools/make_ico.py
"""
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "src-tauri" / "icons" / "knigay.png"
TARGET = ROOT / "src-tauri" / "icons" / "icon.ico"
SIZES = [16, 24, 32, 48, 64, 128, 256]


def main() -> None:
    source = Image.open(SOURCE)
    if source.mode != "RGBA":
        source = source.convert("RGBA")
    if source.size != (256, 256):
        raise SystemExit(f"канонический исходник должен быть 256x256, получено {source.size}")
    source.save(TARGET, format="ICO", sizes=[(s, s) for s in SIZES])
    print(f"written {TARGET} ({TARGET.stat().st_size} bytes) from {SOURCE}")


if __name__ == "__main__":
    main()
