#!/usr/bin/env python3
"""Генерирует src-tauri/icons/icon.ico из канонического исходника.

Канонический исходник иконки — только src-tauri/icons/knigay.png
(256×256 RGBA; он же используется в README и во фронтенде). ICO собирается
из настоящих изображений всех размеров 16–256:

- кадры 16/24/32/48/64 — классический 32-битный BMP (DIB с альфа-каналом
  и AND-маской): их умеет читать любой рендер Windows, включая GDI
  (System.Drawing.Icon, старые диалоги, списки ARP);
- кадры 128/256 — PNG-записи (как рекомендовано Microsoft и как их
  отрисовывает проводник/панель задач).

CI проверяет структуру файла (шаг «Validate Windows app icon structure»)
и не пересобирает иконку.

Запуск: python tools/make_ico.py
"""
import struct
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "src-tauri" / "icons" / "knigay.png"
TARGET = ROOT / "src-tauri" / "icons" / "icon.ico"
PNG_SIZES = {128, 256}
SIZES = [16, 24, 32, 48, 64, 128, 256]


def png_entry(image: Image.Image) -> bytes:
    import io

    buffer = io.BytesIO()
    image.save(buffer, format="PNG")
    return buffer.getvalue()


def bmp_entry(image: Image.Image) -> bytes:
    """32-битный BMP-кадр ICO: BITMAPINFOHEADER + XOR (BGRA) + AND-маска."""
    side = image.size[0]
    rgba = image.convert("RGBA")
    pixels = rgba.load()

    header = struct.pack(
        "<IiiHHIIiiII",
        40,               # biSize
        side,             # biWidth
        side * 2,         # biHeight: XOR + AND вместе
        1,                # biPlanes
        32,               # biBitCount
        0,                # biCompression: BI_RGB
        0,                # biSizeImage
        0, 0,             # biXPelsPerMeter, biYPelsPerMeter
        0, 0,             # biClrUsed, biClrImportant
    )
    # XOR-слой снизу вверх, BGRA.
    xor = bytearray()
    for y in range(side - 1, -1, -1):
        for x in range(side):
            r, g, b, a = pixels[x, y]
            xor += struct.pack("<BBBB", b, g, r, a)
    # AND-маска: 1 бит на пиксель, снизу вверх, строки выровнены на 4 байта.
    row_bytes = ((side + 31) // 32) * 4
    and_mask = bytearray(row_bytes * side)
    return bytes(header) + bytes(xor) + bytes(and_mask)


def main() -> None:
    source = Image.open(SOURCE)
    if source.mode != "RGBA":
        source = source.convert("RGBA")
    if source.size != (256, 256):
        raise SystemExit(f"канонический исходник должен быть 256x256, получено {source.size}")

    images = []
    for size in SIZES:
        resized = source.resize((size, size), Image.LANCZOS)
        data = png_entry(resized) if size in PNG_SIZES else bmp_entry(resized)
        images.append((size, data))

    # Сборка ICO: каталог 6 + 16 байт на запись + данные подряд.
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    directory = b""
    body = b""
    for size, data in images:
        width_byte = 0 if size == 256 else size
        directory += struct.pack(
            "<BBBBHHII", width_byte, width_byte, 0, 0, 1, 32, len(data), offset
        )
        body += data
        offset += len(data)

    TARGET.write_bytes(header + directory + body)
    print(f"written {TARGET} ({TARGET.stat().st_size} bytes) from {SOURCE}")


if __name__ == "__main__":
    main()
