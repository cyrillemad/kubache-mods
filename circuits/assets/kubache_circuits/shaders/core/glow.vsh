#version 430
#include <minecraft:fog.glsl>
#include <minecraft:globals.glsl>
#include <minecraft:projection.glsl>
#include <minecraft:dynamictransforms.glsl>

in vec3 Position;
in uvec2 Sources;
in float Shade;
in ivec3 Origin;

// `Sources`: the first pair and their count, over that the lamp of a gate from 1, or 0 for a wire.
// A source is its place in `strengths` shifted by 8, and how far it is.
layout(std430) readonly buffer Pairs { uint pairs[]; };
layout(std430) readonly buffer Strengths { uint strengths[]; };

out float signal;
out float shade;
out float away;
out float fogAmount;
out vec3 local;

void main() {
    vec3 pos = Position + vec3(Origin - CameraBlockPos) + CameraOffset;
    gl_Position = ProjMat * ModelViewMat * vec4(pos, 1.0);
    int best = 0;
    uint lamp = Sources.y >> 8u;
    if (lamp == 0u) {
        // The same as `Circuits::signal`.
        for (uint i = 0u; i < Sources.y; i++) {
            uint pair = pairs[Sources.x + i];
            best = max(best, int(strengths[pair >> 8u]) - int(pair & 255u));
        }
    } else {
        // Bits of `plate::lamps`. The way that a multiplexer has chosen is faint while it gives
        // nothing.
        uint lamps = strengths[pairs[Sources.x] >> 8u];
        if ((lamps >> (lamp - 1u) & 1u) == 1u) {
            best = lamp > 5u && (lamps >> 4u & 1u) == 0u ? 1 : 255;
        }
    }
    signal = float(best);
    shade = Shade;
    away = length(pos);
    local = Position;
    fogAmount = total_fog_value(fog_spherical_distance(pos), fog_cylindrical_distance(pos), FogEnvironmentalStart, FogEnvironmentalEnd, FogRenderDistanceStart, FogRenderDistanceEnd);
}
