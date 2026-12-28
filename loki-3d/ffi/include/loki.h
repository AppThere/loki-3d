/* C ABI of l3d-ffi (ffi/src/lib.rs): the same six functions as every Loki front end's. Documents the symbols JNA
 * binds on the desktop and Android, and is what Kotlin/Native cinterop will use on iOS. Keep in step with lib.rs.
 *
 * The viewport and pen-input functions of the plan (l3d_viewport_attach, l3d_input, ...) are added beside these in
 * phase 0; until then loki_render_page draws nothing and answers NULL. */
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
#endif
