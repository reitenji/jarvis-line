#pragma once
#include <math.h>

typedef struct { double f; } JLLevel;

// Continue from the current level when another message interrupts the release.
static inline float JLAdvance(JLLevel *level, int speaking, double rate) {
    double f = level->f + (speaking ? 1.0 / (0.45 * rate) : -1.0 / (1.5 * rate));
    level->f = f = fmin(1, fmax(0, f));
    return 1.0 - (1.0 - 0.316227766) * f * f * (3.0 - 2.0 * f);
}
