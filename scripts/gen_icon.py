"""Generate the Wynd app icon (stdlib only).

Draws a supersampled "shared folder" mark (blue gradient rounded square with
a white folder and a network-share glyph cut out of it) and writes only the
build-required assets:
  crates/gui/assets/app.ico       - multi-size Windows icon (16..256)
  crates/gui/assets/app_icon.rgba - raw 256x256 RGBA for the egui window/taskbar icon
  crates/gui/assets/app_icon_32.rgba - raw 32x32 RGBA for the tray icon
"""

import math
import os
import struct
import zlib

BASE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(BASE, "crates", "gui", "assets")

S = 512  # master render size


def smoothstep(edge0, edge1, x):
    if edge0 == edge1:
        return 0.0 if x < edge0 else 1.0
    t = (x - edge0) / (edge1 - edge0)
    t = 0.0 if t < 0.0 else (1.0 if t > 1.0 else t)
    return t * t * (3.0 - 2.0 * t)


def clamp01(x):
    return 0.0 if x < 0.0 else (1.0 if x > 1.0 else x)


def lerp(a, b, t):
    return a + (b - a) * t


def sd_round_box(x, y, cx, cy, hx, hy, r):
    dx = abs(x - cx) - (hx - r)
    dy = abs(y - cy) - (hy - r)
    ax = dx if dx > 0.0 else 0.0
    ay = dy if dy > 0.0 else 0.0
    return math.hypot(ax, ay) + min(max(dx, dy), 0.0) - r


def sd_segment(x, y, ax, ay, bx, by):
    pax, pay = x - ax, y - ay
    bax, bay = bx - ax, by - ay
    denom = bax * bax + bay * bay
    h = clamp01((pax * bax + pay * bay) / denom) if denom > 0.0 else 0.0
    return math.hypot(pax - bax * h, pay - bay * h)


def sd_glyph(x, y):
    # Three share nodes + two capsule links, in 0..1 space.
    nodes = ((0.360, 0.585, 0.050), (0.662, 0.452, 0.050), (0.662, 0.700, 0.050))
    d = 1e9
    for nx, ny, nr in nodes:
        v = math.hypot(x - nx, y - ny) - nr
        if v < d:
            d = v
    # Links (capsules): centre node to both right nodes.
    lw = 0.024  # half thickness
    for (ax, ay), (bx, by) in (((0.360, 0.585), (0.662, 0.452)),
                               ((0.360, 0.585), (0.662, 0.700))):
        v = sd_segment(x, y, ax, ay, bx, by) - lw
        if v < d:
            d = v
    return d


def bg_color(x, y):
    # Diagonal gradient #4FA4FF -> #135FDD, plus a soft top-left sheen.
    t = clamp01((x * 0.55 + y * 0.85 - 0.18) / 0.92)
    c0 = (0.318, 0.671, 1.0)
    c1 = (0.071, 0.356, 0.882)
    r = lerp(c0[0], c1[0], t)
    g = lerp(c0[1], c1[1], t)
    b = lerp(c0[2], c1[2], t)
    # sheen near top-left
    sheen = max(0.0, 1.0 - math.hypot(x - 0.18, y - 0.10) / 0.62) ** 2
    r = lerp(r, 1.0, sheen * 0.16)
    g = lerp(g, 1.0, sheen * 0.16)
    b = lerp(b, 1.0, sheen * 0.16)
    return r, g, b


def render_master():
    buf = bytearray(S * S * 4)
    px = 1.0 / S
    # Icon plate geometry: rounded square with a small margin.
    plate_cx = plate_cy = 0.5
    plate_h = 0.46
    plate_r = 0.185

    # Folder geometry (union of tab + body).
    tab = (0.475, 0.365, 0.245, 0.110, 0.045)   # cx, cy, hx, hy, r
    body = (0.500, 0.585, 0.320, 0.195, 0.060)
    # Shadow offset
    sh_off = 0.022

    idx = 0
    for py in range(S):
        y = (py + 0.5) / S
        for pxx in range(S):
            x = (pxx + 0.5) / S

            # --- plate mask
            d_plate = sd_round_box(x, y, plate_cx, plate_cy, plate_h, plate_h, plate_r)
            a_plate = 1.0 - smoothstep(-px, px, d_plate)
            r, g, b = bg_color(x, y)

            # subtle inner border (lighter top edge, darker bottom edge)
            edge = 1.0 - smoothstep(0.0, 0.018, abs(d_plate + 0.009))
            if edge > 0.0:
                shade = 1.0 + (0.10 if y < 0.5 else -0.08) * edge
                r, g, b = clamp01(r * shade), clamp01(g * shade), clamp01(b * shade)

            # --- drop shadow for the folder
            d_tab_s = sd_round_box(x, y - sh_off, *tab)
            d_body_s = sd_round_box(x, y - sh_off, *body)
            d_fs = d_tab_s if d_tab_s < d_body_s else d_body_s
            a_shadow = (1.0 - smoothstep(-0.01, 0.06, d_fs)) * 0.26
            # composite dark blue shadow under folder
            if a_shadow > 0.0:
                sr, sg, sb = 0.02, 0.14, 0.42
                r = lerp(r, sr, a_shadow)
                g = lerp(g, sg, a_shadow)
                b = lerp(b, sb, a_shadow)

            # --- folder silhouette
            d_tab = sd_round_box(x, y, *tab)
            d_body = sd_round_box(x, y, *body)
            d_folder = d_tab if d_tab < d_body else d_body
            a_folder = 1.0 - smoothstep(-px, px, d_folder)
            if a_folder > 0.0:
                # gentle top-to-bottom white -> ice tint
                ft = clamp01((y - 0.27) / 0.48)
                fr = lerp(1.0, 0.93, ft)
                fg = lerp(1.0, 0.965, ft)
                fb = lerp(1.0, 1.0, ft)
                # share glyph cut-out shows the plate gradient again
                d_glyph = sd_glyph(x, y)
                a_glyph = 1.0 - smoothstep(-px, px, d_glyph)
                if a_glyph > 0.0:
                    gr, gg, gb = bg_color(x, y)
                    # deepen the cut-out slightly for contrast
                    gr, gg, gb = gr * 0.86, gg * 0.88, gb * 0.96
                    fr = lerp(fr, gr, a_glyph)
                    fg = lerp(fg, gg, a_glyph)
                    fb = lerp(fb, gb, a_glyph)
                r = lerp(r, fr, a_folder)
                g = lerp(g, fg, a_folder)
                b = lerp(b, fb, a_folder)

            buf[idx] = int(clamp01(r) * 255.0 + 0.5)
            buf[idx + 1] = int(clamp01(g) * 255.0 + 0.5)
            buf[idx + 2] = int(clamp01(b) * 255.0 + 0.5)
            buf[idx + 3] = int(clamp01(a_plate) * 255.0 + 0.5)
            idx += 4
    return buf


def downsample(src, sw, sh, dw, dh):
    """Premultiplied-alpha box filter to target size."""
    out = bytearray(dw * dh * 4)
    # accumulate floats
    acc = [[0.0, 0.0, 0.0, 0.0] for _ in range(dw * dh)]
    for sy in range(sh):
        fy = (sy + 0.5) * dh / sh
        dy = int(fy)
        if dy >= dh:
            dy = dh - 1
        row = sy * sw * 4
        for sx in range(sw):
            fx = (sx + 0.5) * dw / sw
            dx = int(fx)
            if dx >= dw:
                dx = dw - 1
            i = row + sx * 4
            a = src[i + 3] / 255.0
            j = dy * dw + dx
            a4 = acc[j]
            a4[0] += src[i] * a
            a4[1] += src[i + 1] * a
            a4[2] += src[i + 2] * a
            a4[3] += a
    # number of source samples per destination differs by fractional coverage;
    # for integer ratios this is exact, so we compute weights properly below.
    return None


def resize(src, sw, sh, dw, dh):
    """Area-average resize with exact fractional box coverage (premultiplied)."""
    dst = bytearray(dw * dh * 4)
    sx_scale = sw / dw
    sy_scale = sh / dh
    # Precompute horizontal spans per destination x and vertical per y.
    for dy in range(dh):
        y0 = dy * sy_scale
        y1 = (dy + 1) * sy_scale
        ys = range(int(y0), min(sh, int(math.ceil(y1))))
        for dx in range(dw):
            x0 = dx * sx_scale
            x1 = (dx + 1) * sx_scale
            xs = range(int(x0), min(sw, int(math.ceil(x1))))
            ar = ag = ab = aa = wsum = 0.0
            for sy in ys:
                wy = min(sy + 1, y1) - max(sy, y0)
                if wy <= 0:
                    continue
                row = sy * sw * 4
                for sx in xs:
                    wx = min(sx + 1, x1) - max(sx, x0)
                    if wx <= 0:
                        continue
                    w = wx * wy
                    i = row + sx * 4
                    a = src[i + 3] / 255.0
                    ar += src[i] * a * w
                    ag += src[i + 1] * a * w
                    ab += src[i + 2] * a * w
                    aa += a * w
                    wsum += w
            o = (dy * dw + dx) * 4
            if wsum > 0 and aa > 0:
                dst[o] = int(clamp01(ar / (aa * 255.0)) * 255.0 + 0.5)
                dst[o + 1] = int(clamp01(ag / (aa * 255.0)) * 255.0 + 0.5)
                dst[o + 2] = int(clamp01(ab / (aa * 255.0)) * 255.0 + 0.5)
                dst[o + 3] = int(clamp01(aa / wsum) * 255.0 + 0.5)
    return dst


def png_bytes(w, h, rgba):
    raw = bytearray()
    stride = w * 4
    for y in range(h):
        raw.append(0)
        raw += rgba[y * stride:(y + 1) * stride]

    def chunk(tag, payload):
        c = struct.pack(">I", len(payload)) + tag + payload
        return c + struct.pack(">I", zlib.crc32(tag + payload) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    png += chunk(b"IEND", b"")
    return png


def ico_dib_entry(w, h, rgba):
    # BITMAPINFOHEADER (height doubled for XOR + AND mask)
    hdr = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, w * h * 4, 0, 0, 0, 0)
    xor = bytearray()
    for y in range(h - 1, -1, -1):
        row = rgba[y * w * 4:(y + 1) * w * 4]
        for x in range(0, len(row), 4):
            xor += bytes((row[x + 2], row[x + 1], row[x], row[x + 3]))
    # AND mask: 1 bit per pixel, rows padded to 32 bits, all zero (alpha used)
    mask_row = ((w + 31) // 32) * 4
    and_mask = bytes(mask_row * h)
    return hdr + bytes(xor) + and_mask


def write_ico(path, images):
    """images: list of (size, rgba_or_png_bytes, is_png)."""
    count = len(images)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    entries = bytearray()
    blobs = []
    for size, data, is_png in images:
        if is_png:
            blob = data
        else:
            blob = ico_dib_entry(size, size, data)
        w = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32,
                              len(blob), offset)
        blobs.append(blob)
        offset += len(blob)
    with open(path, "wb") as f:
        f.write(header)
        f.write(entries)
        for b in blobs:
            f.write(b)


def main():
    os.makedirs(ASSETS, exist_ok=True)
    master = render_master()
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    rendered = {}
    for s in sizes:
        if s == S:
            rendered[s] = master
        else:
            rendered[s] = resize(master, S, S, s, s)
    with open(os.path.join(ASSETS, "app_icon.rgba"), "wb") as f:
        f.write(rendered[256])
    with open(os.path.join(ASSETS, "app_icon_32.rgba"), "wb") as f:
        f.write(rendered[32])
    ico_imgs = []
    for s in sizes:
        if s >= 128:
            ico_imgs.append((s, png_bytes(s, s, rendered[s]), True))
        else:
            ico_imgs.append((s, rendered[s], False))
    write_ico(os.path.join(ASSETS, "app.ico"), ico_imgs)
    print("generated icon assets in", ASSETS)


if __name__ == "__main__":
    main()
