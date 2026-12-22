#include "aac_kernel.h"
#include <algorithm>
#include <cmath>
#include <cstring>
#include <vector>

#if defined(__aarch64__)
#include <arm_neon.h>
#elif defined(__SSE2__)
#include <emmintrin.h>
#if defined(__AVX__)
#include <immintrin.h>
#endif
#endif

namespace {

constexpr uint32_t kInvalidIndex = 0xFFFFFFFFu;
constexpr double kEmptyChartSpan = -5.2;

struct Chain {
  uint32_t mask;
  uint32_t reserved;
  double order;
};
struct Slot {
  uint32_t offset;
  uint32_t words;
};
struct Layout {
  uint32_t bytes;
  uint32_t tex_count;
  uint32_t flags;
  uint32_t reserved;
};
struct Field {
  uint32_t offset;
  uint32_t type;
  uint32_t count;
  uint32_t source;
  uint32_t slot;
  uint32_t flags;
};
struct Record {
  uint32_t node_idx;
  uint32_t node_id;
  uint32_t draw_id;
  uint32_t layout_idx;
  uint32_t material_id;
  uint32_t layers;
  uint32_t flags;
  uint32_t side;
  uint32_t force;
  uint32_t chain_off;
  uint32_t chain_count;
  uint32_t field_off;
  uint32_t field_count;
  uint32_t tex_off;
  uint32_t tex_count;
  uint32_t resolver_rec;
  uint32_t storm_span_off;
  uint32_t storm_vh_off;
  double render_order;
  double sphere[4];
  double draw_start;
  double draw_desired;
  double available;
  double instances;
};
struct Pass {
  double proj[16];
  double view[16];
  double cam[3];
  double total_height;
  double jx;
  double jy;
  uint32_t mirror;
  uint32_t width;
  uint32_t height;
  uint32_t top;
  uint32_t mask;
  uint32_t reserved;
};
struct Transform {
  uint32_t rec;
  uint32_t reserved;
  double m[16];
};
struct Patch {
  uint32_t rec;
  uint32_t mask;
  uint32_t draw_id;
  uint32_t layers;
  uint32_t flags;
  uint32_t side;
  uint32_t force;
  uint32_t reserved;
  double render_order;
  double sphere[4];
  double draw_start;
  double draw_desired;
  double available;
  double instances;
  uint32_t tex[8];
};
struct Override {
  uint32_t pass;
  uint32_t rec;
  uint32_t pay_off;
  uint32_t pay_words;
  double draw_start;
  double draw_desired;
  double available;
  double instances;
  double m[16];
};

static_assert(sizeof(Chain) == 16, "");
static_assert(sizeof(Slot) == 8, "");
static_assert(sizeof(Layout) == 16, "");
static_assert(sizeof(Field) == 24, "");
static_assert(sizeof(Record) == 144, "");
static_assert(sizeof(Pass) == 328, "");
static_assert(sizeof(Transform) == 136, "");
static_assert(sizeof(Patch) == 136, "");
static_assert(sizeof(Override) == 176, "");

const uint32_t kStableMagic = 0x31434141u;
const uint32_t kFrameMagic = 0x32434141u;
const uint32_t kVersion = 2;

inline size_t Align8(size_t v) { return (v + 7) & ~size_t(7); }

template <typename T>
inline bool Section(const uint8_t *blob, size_t bytes, size_t &cursor, uint32_t count, const T *&out) {
  cursor = Align8(cursor);
  size_t extent = sizeof(T) * size_t(count);
  if (cursor > bytes || extent > bytes - cursor) return false;
  out = reinterpret_cast<const T *>(blob + cursor);
  cursor += extent;
  return true;
}

enum FieldOp : uint8_t {
  OP_COPY1 = 0,
  OP_COPY2 = 1,
  OP_COPY3 = 2,
  OP_COPY4 = 3,
  OP_COPYN = 4,
  OP_COPY_MAT3 = 5,
  OP_PROJ = 6,
  OP_VIEW = 7,
  OP_MODEL = 8,
  OP_MV = 9,
  OP_NORMAL = 10,
  OP_CAM = 11,
  OP_SHIFT = 12,
  OP_HEIGHT = 13,
  OP_ATLAS_TRANSFORM = 14,
  OP_ATLAS_LIMITS = 15,
  OP_PANE_SIZE = 16,
};

struct FastField {
  uint32_t dst_off;
  uint32_t src_off;
  uint32_t words;
  uint8_t op;
  uint8_t is_val;
  uint8_t dyn_own;
  uint8_t pad;
};

struct Live {
  Record base;
  double matrix[16];
  double cx;
  double cy;
  double cz;
  double radius;
  uint32_t matrix_f32[16];
  uint32_t flipped;
  uint32_t view_off;
  uint32_t view_count;
  uint32_t cache_frame;
  uint32_t cache_start;
  uint32_t cache_const_off;
  uint32_t cache_total;
  uint8_t has_matrix;
  uint8_t sphere_dirty;
  uint8_t radius_dirty;
  uint8_t det_dirty;
  uint8_t f32_dirty;
  Live()
      : base{},
        matrix{},
        cx(0),
        cy(0),
        cz(0),
        radius(0),
        matrix_f32{},
        flipped(0),
        view_off(0),
        view_count(0),
        cache_frame(0),
        cache_start(0),
        cache_const_off(0),
        cache_total(0),
        has_matrix(0),
        sphere_dirty(1),
        radius_dirty(1),
        det_dirty(1),
        f32_dirty(1) {}
};

struct Row {
  uint32_t rec;
  uint32_t material_id;
  uint32_t node_id;
  uint32_t transparent;
  double depth;
  double group_order;
  double render_order;
};

struct State {
  bool loaded = false;
  bool parents_preorder = true;
  uint32_t node_count = 0;
  uint32_t payload_words = 0;
  uint32_t frame_seq = 0;
  std::vector<int32_t> parents;
  std::vector<Live> records;
  std::vector<Layout> layouts;
  std::vector<Chain> chains;
  std::vector<FastField> fast_fields;
  std::vector<FastField> view_fields;
  std::vector<uint32_t> textures;
  std::vector<uint32_t> payload;
  std::vector<uint8_t> node_visible;
  std::vector<uint8_t> eff_visible;
  std::vector<Row> rows;
  std::vector<int32_t> override_index;
  std::vector<uint32_t> ov_touched;
};

inline void Mul4(const double * __restrict a, const double * __restrict b, double * __restrict t) {
#if defined(__aarch64__)
  const float64x2_t a0_lo = vld1q_f64(a + 0);
  const float64x2_t a0_hi = vld1q_f64(a + 2);
  const float64x2_t a1_lo = vld1q_f64(a + 4);
  const float64x2_t a1_hi = vld1q_f64(a + 6);
  const float64x2_t a2_lo = vld1q_f64(a + 8);
  const float64x2_t a2_hi = vld1q_f64(a + 10);
  const float64x2_t a3_lo = vld1q_f64(a + 12);
  const float64x2_t a3_hi = vld1q_f64(a + 14);
  for (int col = 0; col < 4; col++) {
    const double *bc = b + col * 4;
    const float64x2_t b0 = vdupq_n_f64(bc[0]);
    const float64x2_t b1 = vdupq_n_f64(bc[1]);
    const float64x2_t b2 = vdupq_n_f64(bc[2]);
    const float64x2_t b3 = vdupq_n_f64(bc[3]);
    float64x2_t lo = vaddq_f64(vaddq_f64(vaddq_f64(vmulq_f64(a0_lo, b0), vmulq_f64(a1_lo, b1)), vmulq_f64(a2_lo, b2)), vmulq_f64(a3_lo, b3));
    float64x2_t hi = vaddq_f64(vaddq_f64(vaddq_f64(vmulq_f64(a0_hi, b0), vmulq_f64(a1_hi, b1)), vmulq_f64(a2_hi, b2)), vmulq_f64(a3_hi, b3));
    vst1q_f64(t + col * 4, lo);
    vst1q_f64(t + col * 4 + 2, hi);
  }
#elif defined(__AVX__)
  const __m256d a0 = _mm256_loadu_pd(a + 0);
  const __m256d a1 = _mm256_loadu_pd(a + 4);
  const __m256d a2 = _mm256_loadu_pd(a + 8);
  const __m256d a3 = _mm256_loadu_pd(a + 12);
  for (int col = 0; col < 4; col++) {
    const double *bc = b + col * 4;
    __m256d r = _mm256_mul_pd(a0, _mm256_set1_pd(bc[0]));
    r = _mm256_add_pd(r, _mm256_mul_pd(a1, _mm256_set1_pd(bc[1])));
    r = _mm256_add_pd(r, _mm256_mul_pd(a2, _mm256_set1_pd(bc[2])));
    r = _mm256_add_pd(r, _mm256_mul_pd(a3, _mm256_set1_pd(bc[3])));
    _mm256_storeu_pd(t + col * 4, r);
  }
#elif defined(__SSE2__)
  const __m128d a0_lo = _mm_loadu_pd(a + 0);
  const __m128d a0_hi = _mm_loadu_pd(a + 2);
  const __m128d a1_lo = _mm_loadu_pd(a + 4);
  const __m128d a1_hi = _mm_loadu_pd(a + 6);
  const __m128d a2_lo = _mm_loadu_pd(a + 8);
  const __m128d a2_hi = _mm_loadu_pd(a + 10);
  const __m128d a3_lo = _mm_loadu_pd(a + 12);
  const __m128d a3_hi = _mm_loadu_pd(a + 14);
  for (int col = 0; col < 4; col++) {
    const double *bc = b + col * 4;
    const __m128d b0 = _mm_set1_pd(bc[0]);
    const __m128d b1 = _mm_set1_pd(bc[1]);
    const __m128d b2 = _mm_set1_pd(bc[2]);
    const __m128d b3 = _mm_set1_pd(bc[3]);
    __m128d lo = _mm_add_pd(_mm_add_pd(_mm_add_pd(_mm_mul_pd(a0_lo, b0), _mm_mul_pd(a1_lo, b1)), _mm_mul_pd(a2_lo, b2)), _mm_mul_pd(a3_lo, b3));
    __m128d hi = _mm_add_pd(_mm_add_pd(_mm_add_pd(_mm_mul_pd(a0_hi, b0), _mm_mul_pd(a1_hi, b1)), _mm_mul_pd(a2_hi, b2)), _mm_mul_pd(a3_hi, b3));
    _mm_storeu_pd(t + col * 4, lo);
    _mm_storeu_pd(t + col * 4 + 2, hi);
  }
#else
  const double a11 = a[0], a12 = a[4], a13 = a[8], a14 = a[12];
  const double a21 = a[1], a22 = a[5], a23 = a[9], a24 = a[13];
  const double a31 = a[2], a32 = a[6], a33 = a[10], a34 = a[14];
  const double a41 = a[3], a42 = a[7], a43 = a[11], a44 = a[15];
  const double b11 = b[0], b12 = b[4], b13 = b[8], b14 = b[12];
  const double b21 = b[1], b22 = b[5], b23 = b[9], b24 = b[13];
  const double b31 = b[2], b32 = b[6], b33 = b[10], b34 = b[14];
  const double b41 = b[3], b42 = b[7], b43 = b[11], b44 = b[15];
  t[0] = a11 * b11 + a12 * b21 + a13 * b31 + a14 * b41;
  t[1] = a21 * b11 + a22 * b21 + a23 * b31 + a24 * b41;
  t[2] = a31 * b11 + a32 * b21 + a33 * b31 + a34 * b41;
  t[3] = a41 * b11 + a42 * b21 + a43 * b31 + a44 * b41;
  t[4] = a11 * b12 + a12 * b22 + a13 * b32 + a14 * b42;
  t[5] = a21 * b12 + a22 * b22 + a23 * b32 + a24 * b42;
  t[6] = a31 * b12 + a32 * b22 + a33 * b32 + a34 * b42;
  t[7] = a41 * b12 + a42 * b22 + a43 * b32 + a44 * b42;
  t[8] = a11 * b13 + a12 * b23 + a13 * b33 + a14 * b43;
  t[9] = a21 * b13 + a22 * b23 + a23 * b33 + a24 * b43;
  t[10] = a31 * b13 + a32 * b23 + a33 * b33 + a34 * b43;
  t[11] = a41 * b13 + a42 * b23 + a43 * b33 + a44 * b43;
  t[12] = a11 * b14 + a12 * b24 + a13 * b34 + a14 * b44;
  t[13] = a21 * b14 + a22 * b24 + a23 * b34 + a24 * b44;
  t[14] = a31 * b14 + a32 * b24 + a33 * b34 + a34 * b44;
  t[15] = a41 * b14 + a42 * b24 + a43 * b34 + a44 * b44;
#endif
}

inline void Normal3(const double * __restrict mv, double * __restrict out) {
  const double n11 = mv[0], n21 = mv[1], n31 = mv[2];
  const double n12 = mv[4], n22 = mv[5], n32 = mv[6];
  const double n13 = mv[8], n23 = mv[9], n33 = mv[10];
  const double t11 = n33 * n22 - n32 * n23;
  const double t12 = n32 * n13 - n33 * n12;
  const double t13 = n23 * n12 - n22 * n13;
  const double det = n11 * t11 + n21 * t12 + n31 * t13;
  if (det == 0) {
    for (int i = 0; i < 9; i++) out[i] = 0;
    return;
  }
  const double det_inv = 1 / det;
  out[0] = t11 * det_inv;
  out[1] = t12 * det_inv;
  out[2] = t13 * det_inv;
  out[3] = (n31 * n23 - n33 * n21) * det_inv;
  out[4] = (n33 * n11 - n31 * n13) * det_inv;
  out[5] = (n21 * n13 - n23 * n11) * det_inv;
  out[6] = (n32 * n21 - n31 * n22) * det_inv;
  out[7] = (n31 * n12 - n32 * n11) * det_inv;
  out[8] = (n22 * n11 - n21 * n12) * det_inv;
}

inline uint32_t FloatWord(double v) {
  float f = static_cast<float>(v);
  uint32_t w;
  std::memcpy(&w, &f, 4);
  return w;
}

inline void Convert16(const double * __restrict src, uint32_t * __restrict dst) {
#if defined(__aarch64__)
  float *fdst = reinterpret_cast<float *>(dst);
  for (int i = 0; i < 16; i += 4) {
    float32x2_t lo = vcvt_f32_f64(vld1q_f64(src + i));
    float32x2_t hi = vcvt_f32_f64(vld1q_f64(src + i + 2));
    vst1q_f32(fdst + i, vcombine_f32(lo, hi));
  }
#elif defined(__SSE2__)
  float *fdst = reinterpret_cast<float *>(dst);
  for (int i = 0; i < 16; i += 4) {
    __m128 lo = _mm_cvtpd_ps(_mm_loadu_pd(src + i));
    __m128 hi = _mm_cvtpd_ps(_mm_loadu_pd(src + i + 2));
    _mm_storeu_ps(fdst + i, _mm_movelh_ps(lo, hi));
  }
#else
  for (int i = 0; i < 16; i++) dst[i] = FloatWord(src[i]);
#endif
}

inline uint32_t ToU32(double v) {
  if (v >= 0.0 && v < 4294967296.0) return static_cast<uint32_t>(v);
  if (!std::isfinite(v)) return 0;
  double m = std::fmod(std::trunc(v), 4294967296.0);
  if (m < 0) m += 4294967296.0;
  return static_cast<uint32_t>(m);
}

inline bool SafeInteger(double v) {
  return std::isfinite(v) && std::trunc(v) == v && std::fabs(v) <= 9007199254740991.0;
}

inline double KeyOr(double v) { return v == v ? v : 0; }

inline bool RowLess(const Row &a, const Row &b) {
  if (a.transparent != b.transparent) return a.transparent < b.transparent;
  double d = a.group_order - b.group_order;
  if (KeyOr(d) != 0) return d < 0;
  d = a.render_order - b.render_order;
  if (KeyOr(d) != 0) return d < 0;
  if (a.transparent) {
    d = b.depth - a.depth;
    if (KeyOr(d) != 0) return d < 0;
  } else {
    if (a.material_id != b.material_id) return a.material_id < b.material_id;
    d = a.depth - b.depth;
    if (KeyOr(d) != 0) return d < 0;
  }
  return a.node_id < b.node_id;
}

inline uint32_t SlotWords(const Field &f) {
  if (f.count > 1) return f.count * 4;
  switch (f.type) {
    case 0: return 1;
    case 1: return 1;
    case 2: return 2;
    case 3: return 3;
    case 4: return 4;
    case 5: return 9;
    case 6: return 16;
    default: return 0;
  }
}

inline uint32_t DetNeg(const double *m) {
  const double det = m[0] * (m[5] * m[10] - m[9] * m[6]) +
                     m[4] * (m[9] * m[2] - m[1] * m[10]) +
                     m[8] * (m[1] * m[6] - m[5] * m[2]);
  return det < 0 ? 1u : 0u;
}

inline bool IsViewOp(uint8_t op) {
  return op == OP_PROJ || op == OP_VIEW || op == OP_MV || op == OP_NORMAL ||
         op == OP_CAM || op == OP_SHIFT || op == OP_HEIGHT ||
         op == OP_ATLAS_TRANSFORM || op == OP_ATLAS_LIMITS || op == OP_PANE_SIZE;
}

inline void ApplyViewOp(uint8_t op, uint32_t * __restrict dst,
                        const double * __restrict view, const double * __restrict matrix,
                        double * __restrict mv, double * __restrict nm,
                        bool &have_mv, bool &have_nm,
                        const uint32_t * __restrict jproj_u32,
                        const uint32_t * __restrict view_u32,
                        const uint32_t * __restrict cam_u32,
                        const uint32_t * __restrict shift_u32,
                        uint32_t height_u32,
                        const uint32_t * __restrict pane_size_u32,
                        const uint32_t * __restrict atlas_transform_u32,
                        const uint32_t * __restrict atlas_limits_u32) {
  switch (op) {
    case OP_PROJ:
      std::memcpy(dst, jproj_u32, 64);
      break;
    case OP_VIEW:
      std::memcpy(dst, view_u32, 64);
      break;
    case OP_MV:
      if (!have_mv) { Mul4(view, matrix, mv); have_mv = true; }
      Convert16(mv, dst);
      break;
    case OP_NORMAL:
      if (!have_mv) { Mul4(view, matrix, mv); have_mv = true; }
      if (!have_nm) { Normal3(mv, nm); have_nm = true; }
      dst[0] = FloatWord(nm[0]); dst[1] = FloatWord(nm[1]); dst[2] = FloatWord(nm[2]);
      dst[4] = FloatWord(nm[3]); dst[5] = FloatWord(nm[4]); dst[6] = FloatWord(nm[5]);
      dst[8] = FloatWord(nm[6]); dst[9] = FloatWord(nm[7]); dst[10] = FloatWord(nm[8]);
      break;
    case OP_CAM:
      dst[0] = cam_u32[0]; dst[1] = cam_u32[1]; dst[2] = cam_u32[2];
      break;
    case OP_SHIFT:
      dst[0] = shift_u32[0]; dst[1] = shift_u32[1];
      break;
    case OP_HEIGHT:
      dst[0] = height_u32;
      break;
    case OP_PANE_SIZE:
      std::memcpy(dst, pane_size_u32, 8);
      break;
    case OP_ATLAS_TRANSFORM:
      dst[0] = atlas_transform_u32[0]; dst[1] = atlas_transform_u32[1]; dst[2] = atlas_transform_u32[2];
      break;
    case OP_ATLAS_LIMITS:
      dst[0] = atlas_limits_u32[0]; dst[1] = atlas_limits_u32[1];
      dst[2] = atlas_limits_u32[2]; dst[3] = atlas_limits_u32[3];
      break;
  }
}

}

uint32_t aac_abi_version(void) { return kVersion; }

void aac_struct_sizes(uint32_t *out) {
  out[0] = sizeof(Record);
  out[1] = sizeof(Layout);
  out[2] = sizeof(Field);
  out[3] = sizeof(Slot);
  out[4] = sizeof(Chain);
  out[5] = sizeof(Pass);
  out[6] = sizeof(Patch);
  out[7] = sizeof(Override);
  out[8] = sizeof(Transform);
}

void *aac_create(void) { return new State(); }

void aac_destroy(void *state) { delete static_cast<State *>(state); }

int32_t aac_load_scene(void *state_v, const uint8_t *blob, size_t bytes) {
  State *s = static_cast<State *>(state_v);
  if (!s || !blob || bytes < 64) return -1;
  const uint32_t *h = reinterpret_cast<const uint32_t *>(blob);
  if (h[0] != kStableMagic || h[1] != kVersion) return -1;
  const uint32_t node_count = h[2], record_count = h[3], layout_count = h[4];
  const uint32_t chain_count = h[5], field_count = h[6], slot_count = h[7];
  const uint32_t payload_words = h[8], tex_count = h[9];
  if (h[10] != bytes) return -2;
  if (record_count > 1048576 || node_count > 1048576 || payload_words > 16777216) return -2;
  size_t cursor = 64;
  const int32_t *parents = nullptr;
  const Record *records = nullptr;
  const Layout *layouts = nullptr;
  const Chain *chains = nullptr;
  const Field *fields = nullptr;
  const Slot *slots = nullptr;
  const uint32_t *textures = nullptr;
  if (!Section(blob, bytes, cursor, node_count, parents)) return -2;
  if (!Section(blob, bytes, cursor, record_count, records)) return -2;
  if (!Section(blob, bytes, cursor, layout_count, layouts)) return -2;
  if (!Section(blob, bytes, cursor, chain_count, chains)) return -2;
  if (!Section(blob, bytes, cursor, field_count, fields)) return -2;
  if (!Section(blob, bytes, cursor, slot_count, slots)) return -2;
  if (!Section(blob, bytes, cursor, tex_count, textures)) return -2;
  for (uint32_t i = 0; i < record_count; i++) {
    const Record &r = records[i];
    if (r.node_idx >= node_count || r.layout_idx >= layout_count) return -2;
    if (uint64_t(r.chain_off) + r.chain_count > chain_count) return -2;
    if (uint64_t(r.field_off) + r.field_count > field_count) return -2;
    if (uint64_t(r.tex_off) + r.tex_count > tex_count) return -2;
    if (r.resolver_rec != kInvalidIndex && r.resolver_rec >= record_count) return -2;
    const Layout &l = layouts[r.layout_idx];
    if (l.bytes % 4 != 0 || r.tex_count != l.tex_count) return -2;
    const uint32_t layout_words = l.bytes / 4;
    if (r.storm_span_off != kInvalidIndex && r.storm_span_off >= layout_words) return -2;
    if (r.storm_vh_off != kInvalidIndex && r.storm_vh_off >= layout_words) return -2;
    for (uint32_t k = 0; k < r.field_count; k++) {
      const Field &f = fields[r.field_off + k];
      if (f.type > 6 || f.count == 0 || f.source > 11) return -2;
      if (f.source == 0 && f.slot >= slot_count) return -2;
      if (f.source == 0 && slots[f.slot].words != SlotWords(f)) return -2;
      uint32_t span = f.count > 1 ? f.count * 4 : (f.type == 5 ? 12 : SlotWords(f));
      if (uint64_t(f.offset) + span > layout_words) return -2;
    }
  }
  for (uint32_t i = 0; i < slot_count; i++) {
    if (uint64_t(slots[i].offset) + slots[i].words > payload_words) return -2;
  }
  s->node_count = node_count;
  s->payload_words = payload_words;
  s->frame_seq = 0;
  s->parents.assign(parents, parents + node_count);
  bool preorder = true;
  for (uint32_t i = 0; i < node_count; i++) {
    if (parents[i] >= int32_t(i)) { preorder = false; break; }
  }
  s->parents_preorder = preorder;
  s->records.assign(record_count, Live());
  s->layouts.assign(layouts, layouts + layout_count);
  s->chains.assign(chains, chains + chain_count);
  s->fast_fields.resize(field_count);
  s->view_fields.clear();
  s->view_fields.reserve(field_count / 3 + 16);
  for (uint32_t i = 0; i < field_count; i++) {
    const Field &f = fields[i];
    FastField &ff = s->fast_fields[i];
    ff.dst_off = f.offset;
    ff.dyn_own = (f.flags & 1u) ? 1 : 0;
    ff.pad = 0;
    if (f.source == 0) {
      ff.is_val = 1;
      ff.src_off = slots[f.slot].offset;
      ff.words = slots[f.slot].words;
      if (f.count > 1) ff.op = OP_COPYN;
      else if (f.type == 5) ff.op = OP_COPY_MAT3;
      else if (ff.words == 1) ff.op = OP_COPY1;
      else if (ff.words == 2) ff.op = OP_COPY2;
      else if (ff.words == 3) ff.op = OP_COPY3;
      else if (ff.words == 4) ff.op = OP_COPY4;
      else ff.op = OP_COPYN;
    } else {
      ff.is_val = 0;
      ff.src_off = 0;
      ff.words = 0;
      ff.op = static_cast<uint8_t>(OP_PROJ + (f.source - 1));
    }
  }
  for (uint32_t i = 0; i < record_count; i++) {
    Live &live = s->records[i];
    live.base = records[i];
    live.view_off = static_cast<uint32_t>(s->view_fields.size());
    for (uint32_t k = 0; k < live.base.field_count; k++) {
      const FastField &ff = s->fast_fields[live.base.field_off + k];
      if (!ff.is_val && IsViewOp(ff.op)) s->view_fields.push_back(ff);
    }
    live.view_count = static_cast<uint32_t>(s->view_fields.size()) - live.view_off;
  }
  s->textures.assign(textures, textures + tex_count);
  s->payload.assign(payload_words, 0);
  s->node_visible.resize(node_count);
  s->eff_visible.resize(node_count);
  s->rows.reserve(record_count);
  s->override_index.assign(size_t(8) * record_count, -1);
  s->ov_touched.clear();
  s->ov_touched.reserve(32);
  s->loaded = true;
  return 0;
}

int32_t aac_frame(void *state_v, const uint8_t *blob, size_t bytes, uint32_t *out, size_t out_words, size_t *written) {
  State *s = static_cast<State *>(state_v);
  if (written) *written = 0;
  if (!s || !s->loaded || !blob || bytes < 64 || !out) return -5;
  const uint32_t *h = reinterpret_cast<const uint32_t *>(blob);
  if (h[0] != kFrameMagic || h[1] != kVersion) return -1;
  const uint32_t flags = h[2], pass_count = h[3], node_count = h[4];
  const uint32_t transform_count = h[5], patch_count = h[6], override_count = h[7];
  const uint32_t uniform_bytes = h[8], override_words = h[9];
  if (h[10] != bytes) return -2;
  if (node_count != s->node_count || pass_count < 1 || pass_count > 8) return -2;
  size_t cursor = 64;
  const float *bend = nullptr;
  if (flags & 1u) {
    if (!Section(blob, bytes, cursor, 16u, bend)) return -2;
  }
  const Pass *passes = nullptr;
  const uint32_t vis_words = (node_count + 31) / 32;
  const uint32_t *visible = nullptr;
  const Transform *transforms = nullptr;
  const Patch *patches = nullptr;
  const uint8_t *uniforms = nullptr;
  const Override *overrides = nullptr;
  const uint32_t *override_data = nullptr;
  if (!Section(blob, bytes, cursor, pass_count, passes)) return -2;
  if (!Section(blob, bytes, cursor, vis_words, visible)) return -2;
  if (flags & 4u) {
    cursor = Align8(cursor);
    if (cursor > bytes || uniform_bytes > bytes - cursor) return -2;
    uniforms = blob + cursor;
    cursor += uniform_bytes;
    if (!Section(blob, bytes, cursor, transform_count, transforms)) return -2;
    if (!Section(blob, bytes, cursor, patch_count, patches)) return -2;
  } else {
    if (!Section(blob, bytes, cursor, transform_count, transforms)) return -2;
    if (!Section(blob, bytes, cursor, patch_count, patches)) return -2;
    cursor = Align8(cursor);
    if (cursor > bytes || uniform_bytes > bytes - cursor) return -2;
    uniforms = blob + cursor;
    cursor += uniform_bytes;
  }
  if (!Section(blob, bytes, cursor, override_count, overrides)) return -2;
  if (!Section(blob, bytes, cursor, override_words, override_data)) return -2;

  const size_t rec_count = s->records.size();
  Live * __restrict recs = s->records.data();
  for (uint32_t i = 0; i < transform_count; i++) {
    const uint32_t ri = transforms[i].rec;
    if (ri >= rec_count) return -2;
    Live &live = recs[ri];
    if (!live.has_matrix || std::memcmp(live.matrix, transforms[i].m, sizeof(live.matrix)) != 0) {
      std::memcpy(live.matrix, transforms[i].m, sizeof(live.matrix));
      live.has_matrix = 1;
      live.sphere_dirty = 1;
      live.radius_dirty = 1;
      live.det_dirty = 1;
      live.f32_dirty = 1;
    }
  }
  for (uint32_t i = 0; i < patch_count; i++) {
    const Patch &p = patches[i];
    if (p.rec >= rec_count) return -2;
    Live &live = recs[p.rec];
    Record &r = live.base;
    if (p.mask & 1u) r.draw_id = p.draw_id;
    if (p.mask & 2u) {
      r.draw_start = p.draw_start;
      r.draw_desired = p.draw_desired;
      r.available = p.available;
      r.instances = p.instances;
    }
    if (p.mask & 4u) r.render_order = p.render_order;
    if (p.mask & 8u) r.layers = p.layers;
    if (p.mask & 16u) {
      r.flags = p.flags;
      r.side = p.side;
      r.force = p.force;
    }
    if (p.mask & 32u) {
      std::memcpy(r.sphere, p.sphere, sizeof(r.sphere));
      live.sphere_dirty = 1;
      live.radius_dirty = 1;
    }
    if (p.mask & 64u) {
      if (r.tex_count > 8) return -2;
      for (uint32_t k = 0; k < r.tex_count; k++) s->textures[r.tex_off + k] = p.tex[k];
    }
  }

  const uint32_t *payload_ptr = s->payload.data();
  if ((flags & 16u) && uniform_bytes == size_t(s->payload_words) * 4 + 8) {
    uint32_t off, len;
    std::memcpy(&off, uniforms, 4);
    std::memcpy(&len, uniforms + 4, 4);
    if (off != 0 || len != s->payload_words) return -2;
    payload_ptr = reinterpret_cast<const uint32_t *>(uniforms + 8);
  } else {
    size_t u = 0;
    while (u < uniform_bytes) {
      if (uniform_bytes - u < 8) return -2;
      uint32_t off, len;
      std::memcpy(&off, uniforms + u, 4);
      std::memcpy(&len, uniforms + u + 4, 4);
      u += 8;
      if (uint64_t(off) + len > s->payload.size()) return -2;
      if (size_t(len) * 4 > uniform_bytes - u) return -2;
      std::memcpy(s->payload.data() + off, uniforms + u, size_t(len) * 4);
      u += size_t(len) * 4;
    }
  }

  for (uint32_t idx : s->ov_touched) s->override_index[idx] = -1;
  s->ov_touched.clear();
  for (uint32_t i = 0; i < override_count; i++) {
    const Override &o = overrides[i];
    if (o.pass >= pass_count || o.rec >= rec_count) return -2;
    if (uint64_t(o.pay_off) + o.pay_words > override_words) return -2;
    const uint32_t slot = uint32_t(size_t(o.pass) * rec_count + o.rec);
    if (s->override_index[slot] < 0) s->ov_touched.push_back(slot);
    s->override_index[slot] = int32_t(i);
  }

  uint8_t * __restrict eff_vis = s->eff_visible.data();
  if (flags & 8u) {
    for (uint32_t i = 0; i < node_count; i++) {
      eff_vis[i] = static_cast<uint8_t>((visible[i >> 5] >> (i & 31)) & 1u);
    }
  } else if (s->parents_preorder) {
    const int32_t * __restrict pars = s->parents.data();
    for (uint32_t i = 0; i < node_count; i++) {
      const uint8_t nv = static_cast<uint8_t>((visible[i >> 5] >> (i & 31)) & 1u);
      const int32_t p = pars[i];
      eff_vis[i] = p < 0 ? nv : static_cast<uint8_t>(nv & eff_vis[uint32_t(p)]);
    }
  } else {
    uint8_t * __restrict nv = s->node_visible.data();
    const int32_t * __restrict pars = s->parents.data();
    for (uint32_t i = 0; i < node_count; i++) nv[i] = static_cast<uint8_t>((visible[i >> 5] >> (i & 31)) & 1u);
    for (uint32_t i = 0; i < node_count; i++) {
      bool v = nv[i] != 0;
      int32_t p = pars[i];
      uint32_t guard = 0;
      while (v && p >= 0 && guard++ <= node_count) {
        if (!nv[uint32_t(p)]) v = false;
        p = pars[uint32_t(p)];
      }
      eff_vis[i] = v ? 1 : 0;
    }
  }

  s->frame_seq++;
  if (s->frame_seq == 0) {
    for (size_t i = 0; i < rec_count; i++) recs[i].cache_frame = 0;
    s->frame_seq = 1;
  }
  const uint32_t frame_seq = s->frame_seq;
  const bool reduce_storm_base = (flags & 32u) != 0;

  size_t next = 0;
  auto need = [&](size_t n) { return next + n <= out_words; };
  if (!need(4)) return -3;
  out[0] = pass_count;
  out[1] = 0;
  out[2] = (flags & 2u) ? 1 : 0;
  out[3] = (flags & 1u) ? 2 : 0;
  next = 4;
  if (flags & 1u) {
    if (!need(16)) return -3;
    std::memcpy(out + next, bend, 64);
    next += 16;
  }

  const Layout * __restrict layouts_ptr = s->layouts.data();
  const Chain * __restrict chains_ptr = s->chains.data();
  const FastField * __restrict ffields_ptr = s->fast_fields.data();
  const FastField * __restrict vfields_ptr = s->view_fields.data();
  const uint32_t * __restrict tex_ptr = s->textures.data();
  uint32_t zero_atlas[4] = {0, 0, 0, 0};

  for (uint32_t pi = 0; pi < pass_count; pi++) {
    const Pass &pass = passes[pi];
    const bool reduce_storm = reduce_storm_base && pass.mirror == 0 && pass.width >= 64 && pass.height >= 64;
    double pv[16];
    Mul4(pass.proj, pass.view, pv);
    double planes[6][4];
    {
      const double *me = pv;
      const double raw[6][4] = {
          {me[3] - me[0], me[7] - me[4], me[11] - me[8], me[15] - me[12]},
          {me[3] + me[0], me[7] + me[4], me[11] + me[8], me[15] + me[12]},
          {me[3] + me[1], me[7] + me[5], me[11] + me[9], me[15] + me[13]},
          {me[3] - me[1], me[7] - me[5], me[11] - me[9], me[15] - me[13]},
          {me[3] - me[2], me[7] - me[6], me[11] - me[10], me[15] - me[14]},
          {me[3] + me[2], me[7] + me[6], me[11] + me[10], me[15] + me[14]},
      };
      for (int i = 0; i < 6; i++) {
        double len = std::sqrt(raw[i][0] * raw[i][0] + raw[i][1] * raw[i][1] + raw[i][2] * raw[i][2]);
        double inv = 1.0 / len;
        planes[i][0] = raw[i][0] * inv;
        planes[i][1] = raw[i][1] * inv;
        planes[i][2] = raw[i][2] * inv;
        planes[i][3] = raw[i][3] * inv;
      }
    }
    const double shift_x = 2 * pass.jx / double(pass.width);
    const double shift_y = -2 * pass.jy / double(pass.height);
    double jproj[16];
    std::memcpy(jproj, pass.proj, sizeof(jproj));
    jproj[8] = pass.proj[8] - shift_x;
    jproj[9] = pass.proj[9] - shift_y;

    uint32_t jproj_u32[16], view_u32[16];
    Convert16(jproj, jproj_u32);
    Convert16(pass.view, view_u32);
    const uint32_t cam_u32[3] = {FloatWord(pass.cam[0]), FloatWord(pass.cam[1]), FloatWord(pass.cam[2])};
    const uint32_t shift_u32[2] = {FloatWord(shift_x), FloatWord(shift_y)};
    const uint32_t height_u32 = FloatWord(pass.total_height);
    const uint32_t pane_size_u32[2] = {FloatWord(pass.width), FloatWord(pass.height)};

    s->rows.clear();
    const uint32_t pmask = pass.mask;
    for (uint32_t ri = 0; ri < rec_count; ri++) {
      Live &live = recs[ri];
      const Record &r = live.base;
      if (r.flags & 32u) continue;
      if (!eff_vis[r.node_idx]) continue;
      if ((r.layers & pmask) == 0) continue;
      if ((r.flags & 4u) == 0) continue;
      if (!live.has_matrix) return -5;
      if (live.sphere_dirty) {
        const double *m = live.matrix;
        const double x0 = r.sphere[0], y0 = r.sphere[1], z0 = r.sphere[2];
        const double w = 1 / (m[3] * x0 + m[7] * y0 + m[11] * z0 + m[15]);
        live.cx = (m[0] * x0 + m[4] * y0 + m[8] * z0 + m[12]) * w;
        live.cy = (m[1] * x0 + m[5] * y0 + m[9] * z0 + m[13]) * w;
        live.cz = (m[2] * x0 + m[6] * y0 + m[10] * z0 + m[14]) * w;
        live.sphere_dirty = 0;
      }
      const double cx = live.cx, cy = live.cy, cz = live.cz;
      if (r.flags & 2u) {
        if (live.radius_dirty) {
          const double *m = live.matrix;
          const double sx = m[0] * m[0] + m[1] * m[1] + m[2] * m[2];
          const double sy = m[4] * m[4] + m[5] * m[5] + m[6] * m[6];
          const double sz = m[8] * m[8] + m[9] * m[9] + m[10] * m[10];
          live.radius = r.sphere[3] * std::sqrt(std::max(sx, std::max(sy, sz)));
          live.radius_dirty = 0;
        }
        const double neg_r = -live.radius;
        bool culled = false;
        for (int i = 0; i < 6; i++) {
          double d = planes[i][0] * cx + planes[i][1] * cy + planes[i][2] * cz + planes[i][3];
          if (d < neg_r) { culled = true; break; }
        }
        if (culled) continue;
      }
      Row row;
      row.rec = ri;
      row.material_id = r.material_id;
      row.node_id = r.node_id;
      row.transparent = (r.flags & 1u) ? 1u : 0u;
      row.render_order = r.render_order;
      row.depth = (pv[2] * cx + pv[6] * cy + pv[10] * cz + pv[14]) *
                  (1 / (pv[3] * cx + pv[7] * cy + pv[11] * cz + pv[15]));
      double group = 0;
      const uint32_t cc = r.chain_count;
      if (cc > 0) {
        const Chain *ch = chains_ptr + r.chain_off;
        for (uint32_t k = 0; k < cc; k++) {
          if (ch[k].mask & pmask) group = ch[k].order;
        }
      }
      row.group_order = group;
      s->rows.push_back(row);
    }

    const size_t nrows = s->rows.size();
    Row * __restrict rdata = s->rows.data();
    if (nrows <= 48) {
      for (size_t i = 1; i < nrows; i++) {
        Row key = rdata[i];
        size_t j = i;
        while (j > 0 && RowLess(key, rdata[j - 1])) {
          rdata[j] = rdata[j - 1];
          j--;
        }
        rdata[j] = key;
      }
    } else {
      std::stable_sort(rdata, rdata + nrows, RowLess);
    }

    if (!need(24)) return -3;
    const size_t header = next;
    next += 24;
    uint32_t draw_count = 0;
    uint32_t storm_start = 0;
    uint32_t storm_end = 0;
    const int32_t * __restrict ov_row = s->override_index.data() + size_t(pi) * rec_count;

    for (size_t row_i = 0; row_i < nrows; row_i++) {
      const uint32_t ri = rdata[row_i].rec;
      Live &live = recs[ri];
      const Record &r = live.base;
      const Layout &layout = layouts_ptr[r.layout_idx];
      const int32_t oi = ov_row[ri];
      const Override *ov = oi >= 0 ? &overrides[uint32_t(oi)] : nullptr;
      const double first = ov ? ov->draw_start : r.draw_start;
      const double desired = ov ? ov->draw_desired : r.draw_desired;
      const double available = ov ? ov->available : r.available;
      const double instances = ov ? ov->instances : r.instances;
      const double count = std::min(available - first, desired);
      if (!(count > 0 && instances > 0)) continue;
      if (!SafeInteger(count) || !SafeInteger(instances)) return -4;
      if (r.draw_id == 0) return -5;

      const bool storm = reduce_storm && (r.flags & 16u) && storm_start == 0;
      const bool split = r.side == 2 && (r.flags & 1u) && !r.force;
      const uint32_t main_cull = r.side == 1 ? 2u : (split || r.side == 0 ? 1u : 0u);
      const uint32_t first_cull = split ? 2u : main_cull;
      const size_t header_words = 6 + layout.tex_count;
      const size_t aligned_start = (next + header_words + 3) & ~size_t(3);
      const size_t const_words = layout.bytes >> 2;
      const size_t total = (aligned_start - next) + const_words;
      if (!need(total)) return -3;

      const uint32_t u_first = ToU32(first);
      const uint32_t u_count = ToU32(count);
      const uint32_t u_inst = ToU32(instances);
      const bool cacheable = !ov && !storm;
      const size_t first_draw = next;
      uint32_t * __restrict block_ptr = out + aligned_start;

      if (cacheable && live.cache_frame == frame_seq) {
        if ((first_draw & 3) == (live.cache_start & 3)) {
          std::memcpy(out + first_draw, out + live.cache_start, size_t(live.cache_total) * 4);
        } else {
          std::memcpy(out + first_draw, out + live.cache_start, header_words * 4);
          for (size_t k = first_draw + header_words; k < aligned_start; k++) out[k] = 0;
          std::memcpy(block_ptr, out + live.cache_start + live.cache_const_off, layout.bytes);
        }
        out[first_draw + 1] = u_first;
        out[first_draw + 2] = u_count;
        out[first_draw + 3] = u_inst;
        out[first_draw + 4] = first_cull;
        double mv[16], nm[9];
        bool have_mv = false, have_nm = false;
        const FastField *vf_base = vfields_ptr + live.view_off;
        const uint32_t vc = live.view_count;
        for (uint32_t vi = 0; vi < vc; vi++) {
          const FastField &vf = vf_base[vi];
          ApplyViewOp(vf.op, block_ptr + vf.dst_off, pass.view, live.matrix, mv, nm, have_mv, have_nm,
                      jproj_u32, view_u32, cam_u32, shift_u32, height_u32, pane_size_u32, zero_atlas, zero_atlas);
        }
        next = aligned_start + const_words;
        draw_count++;
      } else {
        uint32_t flipped;
        const double *matrix;
        if (ov) {
          matrix = ov->m;
          flipped = DetNeg(matrix);
        } else {
          matrix = live.matrix;
          if (live.det_dirty) {
            live.flipped = DetNeg(matrix);
            live.det_dirty = 0;
          }
          flipped = live.flipped;
        }

        out[next + 0] = r.draw_id;
        out[next + 1] = u_first;
        out[next + 2] = u_count;
        out[next + 3] = u_inst;
        out[next + 4] = first_cull;
        out[next + 5] = flipped;
        const uint32_t tc = layout.tex_count;
        if (tc > 0) {
          const uint32_t *t = tex_ptr + r.tex_off;
          for (uint32_t k = 0; k < tc; k++) out[next + 6 + k] = t[k];
        }
        for (size_t k = next + header_words; k < aligned_start; k++) out[k] = 0;
        std::memset(block_ptr, 0, layout.bytes);

        double mv[16];
        double nm[9];
        bool have_mv = false, have_nm = false;
        const FastField *ff_base = ffields_ptr + r.field_off;
        const uint32_t fc = r.field_count;

        if (!ov || !ov->pay_words) {
          for (uint32_t fi = 0; fi < fc; fi++) {
            const FastField &f = ff_base[fi];
            uint32_t * __restrict dst = block_ptr + f.dst_off;
            switch (f.op) {
              case OP_COPY1:
                dst[0] = payload_ptr[f.src_off];
                break;
              case OP_COPY2:
                dst[0] = payload_ptr[f.src_off];
                dst[1] = payload_ptr[f.src_off + 1];
                break;
              case OP_COPY3:
                dst[0] = payload_ptr[f.src_off];
                dst[1] = payload_ptr[f.src_off + 1];
                dst[2] = payload_ptr[f.src_off + 2];
                break;
              case OP_COPY4:
                std::memcpy(dst, payload_ptr + f.src_off, 16);
                break;
              case OP_COPYN:
                std::memcpy(dst, payload_ptr + f.src_off, size_t(f.words) * 4);
                break;
              case OP_COPY_MAT3: {
                const uint32_t *src = payload_ptr + f.src_off;
                dst[0] = src[0]; dst[1] = src[1]; dst[2] = src[2];
                dst[4] = src[3]; dst[5] = src[4]; dst[6] = src[5];
                dst[8] = src[6]; dst[9] = src[7]; dst[10] = src[8];
                break;
              }
              case OP_MODEL:
                if (ov) {
                  Convert16(matrix, dst);
                } else {
                  if (live.f32_dirty) {
                    Convert16(live.matrix, live.matrix_f32);
                    live.f32_dirty = 0;
                  }
                  std::memcpy(dst, live.matrix_f32, 64);
                }
                break;
              default:
                ApplyViewOp(f.op, dst, pass.view, matrix, mv, nm, have_mv, have_nm,
                            jproj_u32, view_u32, cam_u32, shift_u32, height_u32, pane_size_u32, zero_atlas, zero_atlas);
                break;
            }
          }
        } else {
          uint32_t ov_cursor = ov->pay_off;
          const uint32_t ov_end = ov->pay_off + ov->pay_words;
          for (uint32_t fi = 0; fi < fc; fi++) {
            const FastField &f = ff_base[fi];
            uint32_t * __restrict dst = block_ptr + f.dst_off;
            if (f.is_val) {
              const uint32_t *src;
              if (f.dyn_own) {
                if (ov_cursor + f.words > ov_end) return -2;
                src = override_data + ov_cursor;
                ov_cursor += f.words;
              } else {
                src = payload_ptr + f.src_off;
              }
              if (f.op == OP_COPY_MAT3) {
                dst[0] = src[0]; dst[1] = src[1]; dst[2] = src[2];
                dst[4] = src[3]; dst[5] = src[4]; dst[6] = src[5];
                dst[8] = src[6]; dst[9] = src[7]; dst[10] = src[8];
              } else if (f.words == 1) {
                dst[0] = src[0];
              } else {
                std::memcpy(dst, src, size_t(f.words) * 4);
              }
            } else if (f.op == OP_MODEL) {
              Convert16(matrix, dst);
            } else {
              ApplyViewOp(f.op, dst, pass.view, matrix, mv, nm, have_mv, have_nm,
                          jproj_u32, view_u32, cam_u32, shift_u32, height_u32, pane_size_u32, zero_atlas, zero_atlas);
            }
          }
          if (ov_cursor != ov_end) return -2;
        }

        next = aligned_start + const_words;
        draw_count++;
        if (cacheable) {
          live.cache_frame = frame_seq;
          live.cache_start = uint32_t(first_draw);
          live.cache_const_off = uint32_t(aligned_start - first_draw);
          live.cache_total = uint32_t(total);
        }
      }

      size_t main_draw_start = first_draw;
      size_t main_block_off = aligned_start;

      if (split) {
        main_draw_start = next;
        if ((next & 3) == (first_draw & 3)) {
          if (!need(total)) return -3;
          std::memcpy(out + next, out + first_draw, total * 4);
          out[next + 4] = main_cull;
          main_block_off = next + (aligned_start - first_draw);
          next += total;
        } else {
          const size_t aligned2 = (next + header_words + 3) & ~size_t(3);
          const size_t total2 = (aligned2 - next) + const_words;
          if (!need(total2)) return -3;
          std::memcpy(out + next, out + first_draw, header_words * 4);
          out[next + 4] = main_cull;
          for (size_t k = next + header_words; k < aligned2; k++) out[k] = 0;
          std::memcpy(out + aligned2, out + aligned_start, layout.bytes);
          main_block_off = aligned2;
          next = aligned2 + const_words;
        }
        draw_count++;
      }

      if (storm) {
        if (r.resolver_rec == kInvalidIndex || r.resolver_rec >= rec_count) return -6;
        Live &res_live = recs[r.resolver_rec];
        const Record &rr = res_live.base;
        if (rr.draw_id == 0) return -6;
        const Layout &rl = layouts_ptr[rr.layout_idx];
        const double w = double(pass.width);
        const double h = double(pass.height);
        const double top_d = double(pass.top);
        const double th = pass.total_height;
        const double half_texel = 0.5 / std::ceil(w / 2.0);
        const double atlas_h = std::ceil(th / 2.0) + 1.0;
        const double rows_d = std::ceil(h / 2.0);
        const double first_row = top_d == 0.0 ? 0.0 : atlas_h - rows_d;
        const double scale = rows_d / h / atlas_h;
        if (r.storm_span_off != kInvalidIndex) out[main_block_off + r.storm_span_off] = FloatWord(kEmptyChartSpan);
        if (r.storm_vh_off != kInvalidIndex) out[main_block_off + r.storm_vh_off] = FloatWord(atlas_h);
        storm_start = uint32_t(main_draw_start);
        storm_end = uint32_t(next);
        out[3] |= 1u;

        const uint32_t at_u32[3] = {
          FloatWord(1.0 / w),
          FloatWord(scale),
          FloatWord(first_row / atlas_h - top_d * scale)
        };
        const uint32_t al_u32[4] = {
          FloatWord(half_texel),
          FloatWord((first_row + 0.5) / atlas_h),
          FloatWord(1.0 - half_texel),
          FloatWord((first_row + rows_d - 0.5) / atlas_h)
        };

        const size_t r_hdr = 6 + rl.tex_count;
        const size_t r_aligned = (next + r_hdr + 3) & ~size_t(3);
        const size_t r_cwords = rl.bytes >> 2;
        const size_t r_total = (r_aligned - next) + r_cwords;
        if (!need(r_total)) return -3;

        const double *matrix = ov ? ov->m : live.matrix;
        uint32_t flipped = ov ? DetNeg(matrix) : live.flipped;
        if (!ov && live.det_dirty) {
          live.flipped = DetNeg(matrix);
          live.det_dirty = 0;
          flipped = live.flipped;
        }
        out[next + 0] = rr.draw_id;
        out[next + 1] = u_first;
        out[next + 2] = u_count;
        out[next + 3] = u_inst;
        out[next + 4] = main_cull;
        out[next + 5] = flipped;
        const uint32_t rtc = rl.tex_count;
        if (rtc > 0) {
          const uint32_t *rt = tex_ptr + rr.tex_off;
          for (uint32_t k = 0; k < rtc; k++) out[next + 6 + k] = rt[k];
        }
        for (size_t k = next + r_hdr; k < r_aligned; k++) out[k] = 0;
        uint32_t * __restrict r_block = out + r_aligned;
        std::memset(r_block, 0, rl.bytes);
        double rmv[16], rnm[9];
        bool r_have_mv = false, r_have_nm = false;
        const FastField *rff = ffields_ptr + rr.field_off;
        for (uint32_t fi = 0; fi < rr.field_count; fi++) {
          const FastField &f = rff[fi];
          uint32_t * __restrict dst = r_block + f.dst_off;
          if (f.is_val) {
            if (f.op == OP_COPY_MAT3) {
              const uint32_t *src = payload_ptr + f.src_off;
              dst[0] = src[0]; dst[1] = src[1]; dst[2] = src[2];
              dst[4] = src[3]; dst[5] = src[4]; dst[6] = src[5];
              dst[8] = src[6]; dst[9] = src[7]; dst[10] = src[8];
            } else if (f.words == 1) {
              dst[0] = payload_ptr[f.src_off];
            } else {
              std::memcpy(dst, payload_ptr + f.src_off, size_t(f.words) * 4);
            }
          } else if (f.op == OP_MODEL) {
            if (ov) {
              Convert16(matrix, dst);
            } else {
              if (live.f32_dirty) {
                Convert16(live.matrix, live.matrix_f32);
                live.f32_dirty = 0;
              }
              std::memcpy(dst, live.matrix_f32, 64);
            }
          } else {
            ApplyViewOp(f.op, dst, pass.view, matrix, rmv, rnm, r_have_mv, r_have_nm,
                        jproj_u32, view_u32, cam_u32, shift_u32, height_u32, pane_size_u32, at_u32, al_u32);
          }
        }
        next = r_aligned + r_cwords;
        draw_count++;
      }
    }

    out[header + 0] = pass.mirror;
    out[header + 1] = pass.width;
    out[header + 2] = pass.height;
    out[header + 3] = pass.top;
    out[header + 4] = draw_count;
    out[header + 5] = storm_start;
    out[header + 6] = storm_end;
    out[header + 7] = uint32_t(next);
    Convert16(pv, out + header + 8);
  }
  out[1] = uint32_t(next);
  if (written) *written = next;
  return 0;
}

int32_t aac_step(void *state, const uint8_t *stable_blob, size_t stable_bytes,
                 const uint8_t *frame_blob, size_t frame_bytes,
                 uint32_t *out, size_t out_words, size_t *written) {
  if (stable_blob && stable_bytes > 0) {
    int32_t rc = aac_load_scene(state, stable_blob, stable_bytes);
    if (rc != 0) {
      if (written) *written = 0;
      return rc;
    }
  }
  return aac_frame(state, frame_blob, frame_bytes, out, out_words, written);
}
