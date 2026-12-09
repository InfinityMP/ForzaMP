/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* winrt_xbl_token.c: the fake Xbox Live token. */
#ifndef FI_WINRT_XBL_TOKEN_H
#define FI_WINRT_XBL_TOKEN_H

/* Writes the six token slots of Azimuth's User vtables (net_offsets) and logs "XBL: fake token installed ...". */
void xbl_token_install(void);
#endif
