// ABOUTME: Restricts pinned Shine to one independent-frame streaming format.
// ABOUTME: Keeps allocation ownership inside each encoder instance.
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include "bitstream.h"
#include "layer3.h"
#include "types.h"

struct shazam_mp3_allocator {
  void *context;
  shine_allocate_fn allocate;
  shine_deallocate_fn deallocate;
};
static void *host_allocate(void *context, size_t size) {
  (void)context;
  return malloc(size);
}
static void host_deallocate(void *context, void *pointer) {
  (void)context;
  free(pointer);
}
void *shazam_mp3_open(const struct shazam_mp3_allocator *allocator) {
  shine_config_t config = {0};
  shine_set_config_mpeg_defaults(&config.mpeg);
  config.wave.channels = PCM_STEREO;
  config.wave.samplerate = 48000;
  config.mpeg.mode = STEREO;
  config.mpeg.bitr = 320;
  return shine_initialise(&config,
      allocator ? allocator->allocate : host_allocate,
      allocator ? allocator->deallocate : host_deallocate,
      allocator ? allocator->context : NULL);
}
int shazam_mp3_encode(void *encoder, int16_t *pcm, unsigned char *output) {
  int written = 0;
  unsigned char *frame = shine_encode_buffer_interleaved(encoder, pcm, &written);
  if (written != 960 || !frame) return 1;
  /* MPEG-1 Layer III, no CRC, 320 kbps, 48 kHz, no padding, stereo. */
  if (frame[0] != 0xff || frame[1] != 0xfb ||
      (frame[2] & 0xfe) != 0xe4 || (frame[3] & 0xc0) != 0 ||
      frame[4] != 0 || (frame[5] & 0x80) != 0) return 2;
  memcpy(output, frame, 960);
  return 0;
}
void shazam_mp3_reset(void *encoder) {
  shine_global_config *config = encoder;
  if (!config) return;
  /* Zero mutable per-stream/filter state while preserving precomputed constant tables
   * (subband.fl, mdct.cos_l, l3loop.steptab, l3loop.steptabi, l3loop.int2idx). */
  memset(&config->side_info, 0, sizeof(config->side_info));
  memset(&config->ratio, 0, sizeof(config->ratio));
  memset(&config->scalefactor, 0, sizeof(config->scalefactor));
  memset(config->buffer, 0, sizeof(config->buffer));
  memset(config->pe, 0, sizeof(config->pe));
  memset(config->l3_enc, 0, sizeof(config->l3_enc));
  memset(config->l3_sb_sample, 0, sizeof(config->l3_sb_sample));
  memset(config->mdct_freq, 0, sizeof(config->mdct_freq));
  memset(config->subband.off, 0, sizeof(config->subband.off));
  memset(config->subband.x, 0, sizeof(config->subband.x));
  config->l3loop.xr = NULL;
  config->l3loop.xrmax = 0;
  memset(config->l3loop.en_tot, 0, sizeof(config->l3loop.en_tot));
  memset(config->l3loop.en, 0, sizeof(config->l3loop.en));
  memset(config->l3loop.xrmaxl, 0, sizeof(config->l3loop.xrmaxl));
  config->ResvSize = 0;
  config->ResvMax = 0;
  config->mpeg.slot_lag = -config->mpeg.frac_slots_per_frame;
  if (config->mpeg.frac_slots_per_frame == 0)
    config->mpeg.padding = 0;
  shine_open_bit_stream(&config->bs, config->bs.data, config->bs.data_size);
}
void shazam_mp3_close(void *encoder) {
  shine_close(encoder);
}

#ifdef SHAZAM_ENCODER_PROBE
#include <stdint.h>
struct shazam_allocation_receipt { uintptr_t address; size_t bytes; };
struct shazam_encoder_receipt {
  struct shazam_allocation_receipt config;
  struct shazam_allocation_receipt bitstream;
};
int shazam_mp3_receipt(const void *encoder, struct shazam_encoder_receipt *out) {
  const shine_global_config *config = encoder;
  if (!config || !out || !config->bs.data || config->bs.data_size <= 0) return 1;
  out->config.address = (uintptr_t)config;
  out->config.bytes = sizeof(*config);
  out->bitstream.address = (uintptr_t)config->bs.data;
  out->bitstream.bytes = (size_t)config->bs.data_size;
  return 0;
}
#endif
