// Everything in a frame is a rectangle on the canvas. All colors are premultiplied by opacity.
#include <metal_stdlib>
using namespace metal;

struct Quad {
    float4 area;    // Left, top, width and height on the canvas, in pixels.
    float4 source;  // The part of the texture to show, from 0 to 1.
    float4 color;
    float4 second;
    float4 third;
    float2 canvas;
    float radius;
    float opacity;
    float grow;     // How far the drawing reaches beyond the area, in pixels.
    float kind;     // A number that means something else in each function.
    float softness; // How gradually the edge ends, in pixels.
    float angle;    // Turns the area around `pivot`.
    float2 pivot;
};

struct Pixel {
    float4 position [[position]];
    float2 at;      // The place in the area, from 0 to 1.
};

vertex Pixel corner_of(uint corner [[vertex_id]], constant Quad &q [[buffer(0)]]) {
    float2 side = float2(corner & 1, corner >> 1);
    float2 at = q.area.xy - q.grow + side * (q.area.zw + 2 * q.grow);
    float2 part = (at - q.area.xy) / q.area.zw;
    if (q.angle != 0) {
        float2 d = at - q.pivot;
        float s = sin(q.angle), c = cos(q.angle);
        at = q.pivot + float2(d.x * c - d.y * s, d.x * s + d.y * c);
    }
    return {float4(at.x / q.canvas.x * 2 - 1, 1 - at.y / q.canvas.y * 2, 0, 1), part};
}

// How far `at` is outside of a rectangle with round corners. Negative inside.
static float outside(float2 at, float4 area, float radius) {
    float2 half_size = area.zw / 2;
    float2 d = abs(at - area.xy - half_size) - half_size + radius;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - radius;
}

// Hides the steps between colors that are close, which 8 bits would show.
static float noise(float2 at) {
    return (fract(52.9829189 * fract(dot(at, float2(0.06711056, 0.00583715)))) - 0.5) / 255;
}

// Folds of silk in three colors, one behind the other. `kind` makes each picture different.
fragment float4 waves(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]]) {
    float2 at = in.position.xy / q.canvas;
    float x = at.x * q.canvas.x / q.canvas.y;
    float seed = q.kind * 2.399;
    float slope = 0.35 * sin(seed * 1.3);
    float3 color = mix(q.color.rgb, q.second.rgb, saturate(at.y * 0.9 + 0.25 * sin(x * 1.4 + seed)));
    const int folds = 6;
    for (int i = 0; i < folds; i++) {
        float n = i;
        float part = n / (folds - 1);
        float crest = 0.12 + 0.155 * n + slope * (x - 0.9)
            + 0.13 * sin(x * (1.1 + 0.23 * n) + seed + n * 1.7)
            + 0.045 * sin(x * (2.7 + 0.31 * n) - seed * 0.7 + n * 2.9);
        float below = at.y - crest;
        float3 fold = part < 0.5 ? mix(q.color.rgb, q.second.rgb, part * 2)
                                 : mix(q.second.rgb, q.third.rgb, part * 2 - 1);
        // Light on the crest, and shade towards the next fold.
        fold *= 0.86 + 0.34 * exp(-max(below, 0.0) * 9.0);
        fold += 0.10 * exp(-max(below, 0.0) * 38.0);
        // A soft shadow on what is behind.
        color *= 1 - 0.22 * exp(-max(-below, 0.0) * 22.0) * step(below, 0.0);
        color = mix(color, fold, smoothstep(-0.0012, 0.0012, below));
    }
    return float4(saturate(color) + noise(in.position.xy), 1);
}

// Averages a wide area of a picture of this size. `radius` is in its pixels.
static float3 wide(texture2d<float> image, float2 at, float radius, float2 size) {
    constexpr sampler smooth(filter::linear, mip_filter::linear, address::clamp_to_edge);
    const int taps = 48;
    // Smaller versions of the picture fill the gaps between the places that are read.
    float lod = max(0.0, log2(radius / 3.2));
    float3 sum = 0;
    float weight = 0;
    for (int i = 0; i < taps; i++) {
        float r = sqrt((i + 0.5) / taps);
        float turn = i * 2.39996;
        float w = exp(-2.0 * r * r);
        float2 step = float2(cos(turn), sin(turn)) * r * radius / size;
        sum += image.sample(smooth, at + step, level(lod)).rgb * w;
        weight += w;
    }
    return sum / weight;
}

fragment float4 blurred(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]],
                        texture2d<float> image [[texture(0)]]) {
    constexpr sampler smooth(filter::linear, mip_filter::linear, address::clamp_to_edge);
    if (q.softness < 0.5) {
        return image.sample(smooth, in.at);
    }
    return float4(wide(image, in.at, q.softness, q.canvas) + noise(in.position.xy), 1);
}

// How much of a pixel a mask covers. `second` is the area of the screen and `third.x` its corners.
static float masked(float2 at, constant Quad &q) {
    return saturate(0.5 - outside(at, q.area, q.radius))
        * saturate(0.5 - outside(at, q.second, q.third.x));
}

fragment float4 mask_color(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]]) {
    return float4(q.color.rgb, 1) * masked(in.position.xy, q);
}

// Hides what is below. `image` is a small version of the whole recording.
fragment float4 mask_picture(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]],
                             texture2d<float> image [[texture(0)]]) {
    constexpr sampler smooth(filter::linear, mip_filter::linear, address::clamp_to_edge);
    float2 at = q.source.xy + in.at * q.source.zw;
    float2 size = float2(image.get_width(), image.get_height());
    float3 color;
    if (q.kind == 1) {
        // Squares of the recording, which do not wander while the video zooms.
        float2 middle = (floor(at * size / q.softness) + 0.5) * q.softness / size;
        color = image.sample(smooth, middle, level(log2(q.softness))).rgb;
    } else {
        color = wide(image, at, q.softness, size) + noise(in.position.xy);
    }
    return float4(color, 1) * masked(in.position.xy, q);
}

static float to_line(float2 at, float2 from, float2 to) {
    float2 line = to - from;
    float part = saturate(dot(at - from, line) / max(dot(line, line), 1e-4));
    return length(at - from - part * line);
}

// `source` holds both ends in pixels, `radius` half the stroke and `softness` the sides of the tip.
fragment float4 arrow(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]]) {
    float2 from = q.source.xy, to = q.source.zw, at = in.position.xy;
    float2 back = normalize(from - to) * q.softness;
    float c = cos(0.65), s = sin(0.65);
    float2 left = to + float2(back.x * c - back.y * s, back.x * s + back.y * c);
    float2 right = to + float2(back.x * c + back.y * s, -back.x * s + back.y * c);
    float distance = min(to_line(at, from, to), min(to_line(at, to, left), to_line(at, to, right)));
    distance -= q.radius;
    float cover = saturate(0.5 - distance);
    // A soft shadow keeps it visible on any color.
    float shade = saturate(1 - distance / (q.radius * 2 + 2));
    shade *= 0.35 * shade * (1 - cover);
    return float4(q.color.rgb * cover, cover + shade) * q.opacity;
}

fragment float4 shadow(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]]) {
    float part = saturate(1 - outside(in.position.xy, q.area, q.radius) / q.grow);
    return float4(0, 0, 0, part * part * (3 - 2 * part) * part * q.opacity);
}

fragment float4 sprite(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]],
                       texture2d<float> image [[texture(0)]]) {
    constexpr sampler smooth(filter::linear, mip_filter::linear, address::clamp_to_edge);
    float cover = q.radius > 0 ? saturate(0.5 - outside(in.position.xy, q.area, q.radius)) : 1;
    return image.sample(smooth, q.source.xy + in.at * q.source.zw) * cover * q.opacity;
}

// What a click looks like. `radius` is how far it has got, from 0 to 1.
fragment float4 click(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]]) {
    float2 at = in.at * 2 - 1;
    float r = length(at);
    float pixel = 2 / q.area.z;
    float done = q.radius, left = 1 - done;
    float cover = 0;
    if (q.kind == 0) {          // A ring that gets larger and thinner.
        float size = 0.15 + 0.8 * (1 - left * left * left);
        float wide = 0.03 + 0.11 * left;
        cover = smoothstep(wide + pixel, wide - pixel, abs(r - size)) * left;
        cover = max(cover, 0.25 * left * smoothstep(size, size - pixel * 2, r));
    } else if (q.kind == 1) {   // A disc that fades away.
        float size = 0.35 + 0.5 * (1 - left * left);
        cover = 0.55 * left * smoothstep(size + pixel, size - pixel, r);
    } else if (q.kind == 2) {   // Lines in all directions.
        float turn = atan2(at.y, at.x) / (2 * M_PI_F) * 10;
        float side = abs(fract(turn) - 0.5) / 10 * 2 * M_PI_F * r;
        float from = 0.25 + 0.55 * (1 - left * left), to = from + 0.24 * left;
        cover = smoothstep(0.035 + pixel, 0.035 - pixel, abs(side - 0) )
            * smoothstep(from - pixel, from + pixel, r) * smoothstep(to + pixel, to - pixel, r);
        cover *= saturate(left * 2);
    } else if (q.kind == 4) {   // Two rings, one after the other.
        for (int i = 0; i < 2; i++) {
            float own = saturate(done * 1.35 - i * 0.35), rest = 1 - own;
            float size = 0.12 + 0.82 * (1 - rest * rest);
            float wide = 0.02 + 0.05 * rest;
            float ring = smoothstep(wide + pixel, wide - pixel, abs(r - size));
            cover = max(cover, own > 0 ? ring * rest : 0);
        }
    } else if (q.kind == 5) {   // A soft light that goes out.
        float size = 0.6 + 0.4 * (1 - left * left);
        cover = 0.7 * left * smoothstep(size, size * 0.2, r);
    } else {                    // A soft light that stays.
        cover = 0.38 * smoothstep(1.0, 0.55, r);
    }
    return float4(q.color.rgb, 1) * cover * q.opacity;
}

// `turns` counts the quarter turns to the right that the picture needs.
static float2 turned(float2 at, float turns) {
    if (turns == 1) {
        return float2(at.y, 1 - at.x);
    } else if (turns == 2) {
        return 1 - at;
    } else if (turns == 3) {
        return float2(1 - at.y, at.x);
    }
    return at;
}

// `kind` is 1 for Rec. 601 video, 0 for Rec. 709.
static float3 to_rgb(float y, float2 chroma, float kind) {
    float2 c = chroma - 128.0 / 255;
    y = (y * 255 - 16) / 219;
    c *= 255.0 / 224;
    return kind == 1
        ? float3(y + 1.402 * c.y, y - 0.344136 * c.x - 0.714136 * c.y, y + 1.772 * c.x)
        : float3(y + 1.5748 * c.y, y - 0.187324 * c.x - 0.468124 * c.y, y + 1.8556 * c.x);
}

// `third.x` counts the turns of the picture.
fragment float4 video(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]],
                      texture2d<float> luma [[texture(0)]],
                      texture2d<float> chroma [[texture(1)]]) {
    constexpr sampler smooth(filter::linear, address::clamp_to_edge);
    float distance = outside(in.position.xy, q.area, q.radius);
    float cover = q.softness > 1 ? smoothstep(0.0, -q.softness, distance) : saturate(0.5 - distance);
    if (cover == 0) {
        discard_fragment();
    }
    float2 at = q.source.xy + (in.position.xy - q.area.xy) / q.area.zw * q.source.zw;
    float2 size = float2(luma.get_width(), luma.get_height());
    float2 pixel = abs(q.source.zw) / q.area.zw;
    at = turned(at, q.third.x);
    if (q.third.x == 1 || q.third.x == 3) {
        pixel = pixel.yx;
    }
    // A smaller picture averages four places. One would skip lines, and small text would flicker.
    float2 step = select(float2(0), pixel / 4, pixel * size > 1.0);
    float y = 0;
    for (int i = 0; i < 4; i++) {
        y += luma.sample(smooth, at + step * float2(i & 1 ? 1 : -1, i & 2 ? 1 : -1)).r / 4;
    }
    float3 rgb = to_rgb(y, chroma.sample(smooth, at).rg, q.kind);
    return float4(saturate(rgb), 1) * cover * q.opacity;
}

// The same while it moves from `second` to `color`, as a camera would see it. `third.y` is the
// radius of the corners, compared with the shorter side, and `softness` how many moments count.
fragment float4 video_moving(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]],
                             texture2d<float> luma [[texture(0)]],
                             texture2d<float> chroma [[texture(1)]]) {
    constexpr sampler smooth(filter::linear, address::clamp_to_edge);
    float2 here = in.position.xy;
    // Other moments for each pixel, or single copies of sharp edges could be seen.
    float shift = noise(here) * 255 + 0.5;
    int count = int(q.softness);
    float4 sum = 0;
    for (int i = 0; i < count; i++) {
        float4 area = mix(q.second, q.color, (i + shift) / count);
        float cover = saturate(0.5 - outside(here, area, q.third.y * min(area.z, area.w)));
        if (cover > 0) {
            float2 at = turned(q.source.xy + (here - area.xy) / area.zw * q.source.zw, q.third.x);
            float3 rgb = to_rgb(luma.sample(smooth, at).r, chroma.sample(smooth, at).rg, q.kind);
            sum += float4(saturate(rgb), 1) * cover;
        }
    }
    return sum / count;
}

// A picture that moves from `second.xy` to `second.zw`, in its own widths and heights.
fragment float4 sprite_moving(Pixel in [[stage_in]], constant Quad &q [[buffer(0)]],
                              texture2d<float> image [[texture(0)]]) {
    constexpr sampler smooth(filter::linear, mip_filter::linear, address::clamp_to_edge);
    float shift = noise(in.position.xy) * 255 + 0.5;
    int count = int(q.softness);
    float4 sum = 0;
    for (int i = 0; i < count; i++) {
        float2 at = in.at - mix(q.second.xy, q.second.zw, (i + shift) / count);
        if (all(at >= 0) && all(at <= 1)) {
            sum += image.sample(smooth, at, level(q.kind));
        }
    }
    return sum / count * q.opacity;
}
