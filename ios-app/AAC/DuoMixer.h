#pragma once
#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct DuoMixer DuoMixer;

typedef struct {
    uint64_t frames;
    uint64_t blocks;
    uint64_t idleBlocks;
    uint64_t starts;
    uint64_t discontinuities;
    uint64_t capacityFailures;
    uint64_t lostMarkers;
    uint32_t lastBlock;
    uint32_t highWater;
    uint32_t voices;
} DuoMetrics;

typedef struct {
    uint64_t host;
    uint32_t offset;
    uint32_t late;
    int32_t reel;
    int32_t first;
    int32_t voice;
    double triggered;
    double submitted;
    double presented;
} DuoMarker;

DuoMixer *DuoCreate(void);
void DuoDestroy(DuoMixer *mixer);
int32_t DuoDelay(int32_t actual, int32_t expected);
bool DuoSeam(float *samples, int32_t length, int32_t first, int32_t frames, int32_t padding);
bool DuoBind(DuoMixer *mixer, int32_t reel, const float *left, const float *right, int32_t length);
bool DuoRelease(DuoMixer *mixer, int32_t reel);
int32_t DuoSubmit(DuoMixer *mixer, const double *data, int32_t length, double submitted, double presented);
bool DuoRender(DuoMixer *mixer, float *left, float *right, uint32_t frames, double sampleTime, uint64_t host);
DuoMetrics DuoRead(const DuoMixer *mixer);
typedef struct {
    uint64_t ordinal;
    uint64_t elapsed;
    uint64_t whole;
    uint32_t frames;
    uint32_t voices;
    uint32_t commands;
    uint32_t fresh;
} DuoCost;
bool DuoTakeCost(DuoMixer *mixer, DuoCost *out);
bool DuoNext(DuoMixer *mixer, DuoMarker *marker);

#ifdef __cplusplus
}
#endif

#include "Metal/aac_kernel.h"
