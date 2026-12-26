#pragma once
#include <stdint.h>

#define MIAU_GLASS_SHM_NAME "/miau-liquid-glass-v1"
#define MIAU_GLASS_MAGIC    0x4D494155u
#define MIAU_GLASS_VERSION  1u
#define MIAU_MAX_RECTS      48
#define MIAU_MAX_LIVE       4

#define MIAU_FLAG_APPS      1u

enum MiauWinId {
    MIAU_WIN_NONE         = 0,
    MIAU_WIN_DOCK         = 1,
    MIAU_WIN_LAUNCHER     = 2,
    MIAU_WIN_QUICK_PANEL  = 3,
    MIAU_WIN_CLIPBOARD    = 4,
    MIAU_WIN_OVERFLOW     = 5,
    MIAU_WIN_CONTEXT_MENU = 6,
    MIAU_WIN_PREVIEW      = 7,
    MIAU_WIN_NOTIFICATION = 8,
    MIAU_WIN_WIDGETS      = 9,
    // Other programs of the shell, as whole windows: they may be in another process
    MIAU_WIN_APP          = 10,
    MIAU_WIN_APP_MENU     = 11,
};

struct MiauSurfaceParams {
    uint32_t use_liquid;
    float bevel;
    float profile;
    float thickness;
    float rim;
    float refraction;
    float frost;
    float rim_clear;
    float chroma;
    float specular;
    float shade;
    float saturation;
    float tint;
    float ior;
    float glass_color; // 0xRRGGBB + 1; 0 = keep the shader's own color
    float edge_color;
};

struct MiauYoshukeParams {
    float max_z;
    float displacement_scale;
    float profile_shape_n;
    float ior;
    float chroma_strength;
    float corner_smoothing;
    float rim_width;
    float rim_intensity;
    float rim_directional_power;
    float rim_power;
    float specular_intensity;
    float shininess;
    float sheen_intensity;
    float light_angle_deg;
    float ao_intensity;
    float ao_radius;
    float tint_strength;
    float blur_radius;
    uint32_t highlight_backdrop_color;
    uint32_t lens_flip;
};

struct MiauGlassRect {
    uint32_t win_id;
    uint32_t surface_idx;
    float x;
    float y;
    float w;
    float h;
    float radius;
    float scale_x;
    float scale_y;
    float rot_deg;
    float alpha;
    float pad0;
};

// A window the effect moves by itself while its content stays as it was last drawn (drag, entrance).
// The panel is drawn inside the window at `base`, or at `next` once the commit that follows `gen` lands.
struct MiauLiveWindow {
    uint32_t win_id; // 0 = unused
    uint32_t gen;
    float base_x;
    float base_y;
    float next_x;
    float next_y;
};

struct MiauGlassShm {
    uint32_t magic;
    uint32_t version;
    uint32_t seq;
    int32_t  owner_pid;
    uint32_t enabled;
    uint32_t engine;
    uint32_t dark;
    float    intensity;
    float    passthrough_alpha;
    uint32_t rect_count;
    uint32_t config_gen;
    uint32_t flags; // what the running effect can do, for the other programs: MIAU_FLAG_*
    struct MiauSurfaceParams surfaces[5];
    struct MiauYoshukeParams yoshuke;
    struct MiauGlassRect     rects[MIAU_MAX_RECTS];
    // Added at the end: everything above keeps its place for older versions
    struct MiauLiveWindow    live[MIAU_MAX_LIVE];
};
