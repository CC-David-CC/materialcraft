fn wave_coverage(x: f32, cycles: f32) -> f32 {
    // Preserve the phase bits that the CPU gets from its widened product
    let phase = x * cycles;
    let low = fma(x, cycles, -phase);
    let distance = abs((phase - round(phase)) + (low - round(low)));
    let fraction = min(distance, 1.0 - distance);
    let triangle = 1.0 - 4.0 * fraction;
    let parabola = fma(-abs(triangle), triangle, 2.0 * triangle);
    let correction = 0.22393668;
    let wave = parabola * fma(correction, abs(parabola), 1.0 - correction);
    return 0.5 * wave + 0.5;
}
