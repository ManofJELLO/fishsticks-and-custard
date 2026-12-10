#version 440

// A rounded rectangle raised out of the background or pressed into it, with
// its soft shadows, drawn in one pass.
//
// The shadows are a Gaussian falloff from the shape's signed distance, so
// they have no stops to show as lines, and the result is dithered, so a
// shadow that crosses only a handful of 8-bit levels does not show them as
// steps. The dither is sized by what reaches the screen, not by the shadow's
// alpha: a faint shadow tail is where the levels are widest apart, so that is
// where the dither is needed most. `make shaders` compiles this into neu.frag.qsb, which is committed,
// and copies it into the Quickshell bar (crates/custard-core/bar), which
// draws with it too: one shader for both, and a test holds them the same.
// The Custard Qt style draws the same shapes in C++ (qtstyle/neu.cpp). The
// numbers they are drawn with are in style/spec.toml.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 size;      // the effect item, in pixels
    vec4 shape;     // the shape inside it: x, y, width, height
    float radius;
    float offset;   // how far the light moves the shadows
    float blur;     // the shadows' Gaussian sigma
    float sunk;     // 0 raised, 1 pressed in
    vec4 fill;      // premultiplied, as Qt passes colors
    vec4 dark;
    vec4 light;
    vec4 ground;    // the background the shadows fall on
    float convex;   // how far a raised face curves toward the light, 0 flat
    float framed;   // 1: a pressed-in shape paints the ground around itself
    float glass;    // 1: acrylic's floating look, lit from straight above
    float outside;  // 1: a raised shape's shadows only outside it, so a
                    // see-through face (the bar's) does not show them
};

float box(vec2 p, vec2 half_, float r)
{
    vec2 q = abs(p) - half_ + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

// Abramowitz and Stegun 7.1.26: good to 1.5e-7, far below one 8-bit level.
float erf_(float x)
{
    float a = abs(x);
    float t = 1.0 / (1.0 + 0.3275911 * a);
    float y = 1.0 - ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t
                      - 0.284496736) * t + 0.254829592) * t * exp(-a * a);
    return sign(x) * y;
}

// How much of a shape blurred by `blur` lies over a point `d` from its edge.
float soft(float d)
{
    return 0.5 - 0.5 * erf_(d / (max(blur, 0.5) * 1.41421356));
}

// Premultiplied `top` over `under`.
vec4 over(vec4 top, vec4 under)
{
    return top + under * (1.0 - top.a);
}

void main()
{
    vec2 half_ = shape.zw * 0.5;
    vec2 p = qt_TexCoord0 * size - (shape.xy + half_);
    float r = min(radius, min(half_.x, half_.y));
    vec2 o = vec2(offset);

    float d = box(p, half_, r);
    float cover = clamp(0.5 - d, 0.0, 1.0);

    vec4 c;
    if (sunk < 0.5 && glass > 0.5) {
        // A floating card: one shadow cast straight down, outside the card
        // only, so its see-through face does not show it; and a rim of
        // light a pixel and a half wide just inside the edge, brightest
        // along the top, as on a sheet of frosted acrylic.
        vec4 drop = dark * soft(box(p - vec2(0.0, offset), half_, r));
        float band = clamp(d + 1.5, 0.0, 1.0) * cover;
        float top = mix(0.3, 1.0, clamp(0.5 - 0.5 * p.y / max(half_.y, 1.0), 0.0, 1.0));
        c = over(light * (band * top), over(fill * cover, drop * (1.0 - cover)));
    } else if (sunk < 0.5) {
        // Lit at the top left, so the dark shadow falls to the bottom right
        // and the light one to the top left.
        vec4 shadows = over(light * soft(box(p + o, half_, r)),
                            dark * soft(box(p - o, half_, r)));
        // A small face is curved: lighter toward the top left and darker
        // toward the bottom right, as Custard draws it for Qt apps. The curve
        // spans the whole face, so on a card it would read as a gradient
        // across a flat surface: it fades out between 48 and 96 pixels on
        // the short side.
        float bend = convex * clamp((48.0 - min(half_.x, half_.y)) / 24.0, 0.0, 1.0);
        float t = clamp(-(p.x / max(half_.x, 1.0) + p.y / max(half_.y, 1.0)) * 0.5, -1.0, 1.0);
        vec4 face = fill;
        face.rgb = mix(fill.rgb, vec3(t > 0.0 ? fill.a : 0.0), bend * abs(t));
        c = over(face * cover, shadows * (1.0 - cover * outside));
    } else {
        // The rim stands over the floor: its top and left edges shade it,
        // and light comes back off its bottom and right.
        // In acrylic the light is straight above: shade along the top
        // only, light along the bottom.
        vec2 so = glass > 0.5 ? vec2(0.0, offset) : o;
        float shade = 1.0 - soft(box(p - so, half_, r));
        float glint = 1.0 - soft(box(p + so, half_, r));
        c = over(light * glint, over(dark * shade, fill)) * cover;
        // Framed, the ground covers what lies outside the shape, so content
        // scrolling in a rounded well is hidden in its corners too.
        c += ground * ((1.0 - cover) * framed);
    }

    // How far this pixel moves the ground under it, in 8-bit levels. A flat
    // face the color of the ground moves it not at all and stays clean; any
    // shading that moves it by a level or more gets the full dither.
    vec3 moved = abs(c.rgb - ground.rgb * c.a) * 255.0;
    float w = clamp(max(moved.r, max(moved.g, moved.b)), 0.0, 1.0);

    // Interleaved gradient noise, half a level either way on the screen.
    // Added to premultiplied color it shifts the blended result by the same
    // amount whatever the alpha, so it is not scaled down by it.
    float n = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    c.rgb = max(c.rgb + (n - 0.5) / 255.0 * w, 0.0);

    fragColor = c * qt_Opacity;
}
