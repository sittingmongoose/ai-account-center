#pragma once
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
uint32_t aac_abi_version(void);
void aac_struct_sizes(uint32_t *out);
void *aac_create(void);
void aac_destroy(void *state);
int32_t aac_load_scene(void *state, const uint8_t *blob, size_t bytes);
int32_t aac_frame(void *state, const uint8_t *blob, size_t bytes, uint32_t *out, size_t out_words, size_t *written);
int32_t aac_step(void *state, const uint8_t *stable_blob, size_t stable_bytes, const uint8_t *frame_blob, size_t frame_bytes, uint32_t *out, size_t out_words, size_t *written);
#ifdef __cplusplus
}
#endif
