"""生成 G304 控制台的应用图标（蓝色圆角徽章 + 白色游戏鼠标剪影）。

输出：
  assets/icon.png      1024px 预览图
  assets/g304ctl.ico   多尺寸 Windows 图标（16/20/24/32/40/48/64 为 32 位 BMP，128/256 为 PNG）
  assets/icon_sheet.png 各尺寸放大对比（仅供检查）

用法：python tools/make_icon.py
"""
import io
import os
import struct
from PIL import Image, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(os.path.dirname(HERE), "assets")

S = 2  # 逻辑坐标 1024 -> 实际绘制 2048（再下采样，获得平滑边缘）
W = 1024 * S


def sc(*v):
    return [int(round(x * S)) for x in v]


def vertical_gradient(size, top, bottom):
    img = Image.new("RGB", (size, size))
    px = img.load()
    for y in range(size):
        t = y / (size - 1)
        c = tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        for x in range(size):
            px[x, y] = c
    return img


def build_master():
    # ---- 1. 蓝色圆角徽章 ----
    badge_mask = Image.new("L", (W, W), 0)
    ImageDraw.Draw(badge_mask).rounded_rectangle(sc(26, 26, 1000, 1000), radius=232 * S, fill=255)

    grad = vertical_gradient(W, (34, 199, 255), (10, 86, 222)).convert("RGBA")
    badge = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    badge.paste(grad, (0, 0), badge_mask)

    # 顶部柔和高光
    gloss = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    ImageDraw.Draw(gloss).ellipse(sc(120, -260, 980, 430), fill=(255, 255, 255, 46))
    gloss = gloss.filter(ImageFilter.GaussianBlur(70 * S))
    badge = Image.alpha_composite(badge, Image.composite(gloss, Image.new("RGBA", (W, W), (0, 0, 0, 0)), badge_mask))

    # ---- 2. 鼠标投影 ----
    shadow = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle(sc(360, 286, 680, 838), radius=170 * S, fill=(4, 30, 96, 110))
    shadow = shadow.filter(ImageFilter.GaussianBlur(26 * S))
    badge = Image.alpha_composite(badge, Image.composite(shadow, Image.new("RGBA", (W, W), (0, 0, 0, 0)), badge_mask))

    # ---- 3. 鼠标本体（白色，带轻微上下渐变） ----
    layer = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)

    # 左侧两个侧键（从机身左侧凸出）
    d.rounded_rectangle(sc(298, 506, 410, 562), radius=28 * S, fill=(255, 255, 255, 255))
    d.rounded_rectangle(sc(298, 592, 410, 648), radius=28 * S, fill=(255, 255, 255, 255))

    body_box = sc(352, 236, 672, 800)
    body_mask = Image.new("L", (W, W), 0)
    ImageDraw.Draw(body_mask).rounded_rectangle(body_box, radius=168 * S, fill=255)

    body_grad = vertical_gradient(W, (255, 255, 255), (226, 237, 250)).convert("RGBA")
    body = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    body.paste(body_grad, (0, 0), body_mask)
    layer = Image.alpha_composite(layer, body)
    d = ImageDraw.Draw(layer)

    # 左右键中缝（从顶部开口向下）
    seam = (10, 96, 216, 255)
    d.rounded_rectangle(sc(492, 236, 532, 520), radius=20 * S, fill=seam)

    # 滚轮：深蓝底座 + 浅蓝内芯
    d.rounded_rectangle(sc(462, 312, 562, 470), radius=50 * S, fill=(9, 86, 206, 255))
    d.rounded_rectangle(sc(486, 342, 538, 440), radius=26 * S, fill=(124, 214, 255, 255))
    # 滚轮纹理（大尺寸下可见）
    for gy in (372, 391, 410):
        d.rounded_rectangle(sc(486, gy, 538, gy + 8), radius=4 * S, fill=(56, 160, 240, 255))

    # 掌托处的 DPI 指示灯条
    d.rounded_rectangle(sc(452, 702, 572, 732), radius=15 * S, fill=(96, 190, 255, 255))

    badge = Image.alpha_composite(badge, layer)

    # 徽章内描边高光
    outline = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    ImageDraw.Draw(outline).rounded_rectangle(sc(30, 30, 996, 996), radius=228 * S, outline=(255, 255, 255, 56), width=5 * S)
    badge = Image.alpha_composite(badge, outline)
    return badge


def write_ico(images, path):
    """手写 ICO：小尺寸用 32 位 BMP（兼容性最好），大尺寸用 PNG 压缩。"""
    entries = []
    blobs = []
    for size, img in images:
        img = img.convert("RGBA")
        if size >= 128:
            buf = io.BytesIO()
            img.save(buf, "PNG", optimize=True)
            data = buf.getvalue()
        else:
            px = img.load()
            xor = bytearray()
            for y in range(size - 1, -1, -1):
                for x in range(size):
                    r, g, b, a = px[x, y]
                    xor += bytes((b, g, r, a))
            row_bytes = ((size + 31) // 32) * 4
            and_mask = bytearray()
            for y in range(size - 1, -1, -1):
                row = bytearray(row_bytes)
                for x in range(size):
                    if px[x, y][3] < 16:
                        row[x // 8] |= 0x80 >> (x % 8)
                and_mask += row
            header = struct.pack(
                "<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(xor) + len(and_mask), 0, 0, 0, 0
            )
            data = header + bytes(xor) + bytes(and_mask)
        b = size if size < 256 else 0
        entries.append((b, b, 0, 0, 1, 32, len(data)))
        blobs.append(data)

    out = bytearray()
    out += struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    for (w, h, cc, res, planes, bits, nbytes), blob in zip(entries, blobs):
        out += struct.pack("<BBBBHHII", w, h, cc, res, planes, bits, nbytes, offset)
        offset += len(blob)
    for blob in blobs:
        out += blob
    with open(path, "wb") as f:
        f.write(out)


def main():
    os.makedirs(ASSETS, exist_ok=True)
    master = build_master()
    master.resize((1024, 1024), Image.LANCZOS).save(os.path.join(ASSETS, "icon.png"))

    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    imgs = [(s, master.resize((s, s), Image.LANCZOS)) for s in sizes]
    write_ico(imgs, os.path.join(ASSETS, "g304ctl.ico"))

    # 检查用对比图：各尺寸放大到 128 并排
    sheet = Image.new("RGBA", (128 * len(sizes) + 16 * (len(sizes) + 1), 160), (245, 246, 248, 255))
    x = 16
    for s, im in imgs:
        big = im.resize((128, 128), Image.NEAREST)
        sheet.alpha_composite(big, (x, 16))
        x += 128 + 16
    sheet.save(os.path.join(ASSETS, "icon_sheet.png"))
    print("ico size:", os.path.getsize(os.path.join(ASSETS, "g304ctl.ico")), "bytes")


if __name__ == "__main__":
    main()
