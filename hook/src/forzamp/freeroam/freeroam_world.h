/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* freeroam_world.c: the world, its association and the device addresses. */
#ifndef FI_FREEROAM_WORLD_H
#define FI_FREEROAM_WORLD_H
#include "../../core/forzamp_base.h"

int fr_world_set_override(const wchar_t *world);
void fr_world_set_local(const char *text);
void fr_world_vtables(void **address_statics, void **template_statics);
#endif
