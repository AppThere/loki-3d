/* C ABI of l3d-ffi (ffi/src/lib.rs): the same six functions as every Loki front end's, and the 3D view's three.
 * Documents the symbols JNA binds on the desktop and Android, and is what Kotlin/Native cinterop will use on iOS.
 * Keep in step with lib.rs.
 *
 * loki_render_page draws nothing and answers NULL: the 3D view is opened with the "viewport.attach" method and drawn
 * with l3d_viewport_frame, or l3d_viewport_present where it has a window surface. */
#ifndef LOKI_H
#define LOKI_H
#include <stddef.h>
#include <stdint.h>

typedef struct LokiSession LokiSession;

LokiSession *loki_session_new(void);
void loki_session_free(LokiSession *s);

/* Returns {"ok":true,"result":...} or {"ok":false,"error":"..."}; free with loki_string_free. */
char *loki_call(LokiSession *s, const char *method, const char *params_json);
void loki_string_free(char *p);

/* Straight-alpha RGBA8, width*height*4 bytes; free with loki_buffer_free. NULL on failure, and always NULL for now. */
uint8_t *loki_render_page(LokiSession *s, uint32_t page, float scale, uint32_t *width, uint32_t *height, uint32_t *pages);
void loki_buffer_free(uint8_t *p, size_t len);

/* The next frame of 3D view `view` (an id from "viewport.attach"), straight-alpha RGBA8, width*height*4 bytes; free
 * with loki_buffer_free. NULL with width = height = 0 when nothing changed or drawing failed ("viewport.stats" says
 * why). */
uint8_t *l3d_viewport_frame(uint64_t view, uint32_t *width, uint32_t *height);

/* Queues `count` packed pointer samples of 56 bytes each (layout in l3d-engine's input.rs). 0 when taken, -1 when the
 * view is gone or a sample is malformed. */
int32_t l3d_input(uint64_t view, const uint8_t *samples, uint32_t count);

/* Draws 3D view `view` onto its window surface (handed over on Android by AndroidViewSurface.attach) if anything
 * changed. 1 when it drew, 0 when nothing changed or the window took no frame, -1 when the view has no surface (use
 * l3d_viewport_frame), -2 when the view is gone or drawing failed ("viewport.stats" says why). */
int32_t l3d_viewport_present(uint64_t view);
#endif
