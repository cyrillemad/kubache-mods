#version 430
#include <minecraft:fog.glsl>

in float signal;
in float shade;
in float away;
in float fogAmount;
in vec3 local;
out vec4 fragColor;

void main() {
    // The dark form of the wire is under this.
    if (signal < 0.5 || away > 64.0) {
        discard;
    }
    float glow = signal / 255.0;
    vec3 color = mix(vec3(0.42, 0.06, 0.03), vec3(1.0, 0.22, 0.10), sqrt(glow));
    // Pixels of the same size as on the wire, so that it does not look painted over.
    vec3 pixel = floor(local * 16.0 + 0.01);
    float grain = fract(sin(dot(pixel, vec3(12.9898, 78.233, 37.719))) * 43758.5453);
    color *= shade * (0.90 + 0.16 * grain);
    fragColor = vec4(mix(color, FogColor.rgb, fogAmount * FogColor.a), 1.0);
}
