#version 430
#include <minecraft:fog.glsl>
#include <minecraft:globals.glsl>
#include <minecraft:projection.glsl>
#include <minecraft:dynamictransforms.glsl>

in vec3 Position;
in uvec2 Sources;
in float Shade;
in ivec3 Origin;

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
    // The same as `Circuits::signal`.
    int best = 0;
    for (uint i = 0u; i < Sources.y; i++) {
        uint pair = pairs[Sources.x + i];
        best = max(best, int(strengths[pair >> 8u]) - int(pair & 255u));
    }
    signal = float(best);
    shade = Shade;
    away = length(pos);
    local = Position;
    fogAmount = total_fog_value(fog_spherical_distance(pos), fog_cylindrical_distance(pos), FogEnvironmentalStart, FogEnvironmentalEnd, FogRenderDistanceStart, FogRenderDistanceEnd);
}
