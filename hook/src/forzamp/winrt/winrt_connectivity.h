/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* winrt_connectivity.c: the connectivity level the game's lobby asks for, as the activation's filter. */
#ifndef FI_WINRT_CONNECTIVITY_H
#define FI_WINRT_CONNECTIVITY_H
#include "../../core/forzamp_base.h"

extern const unsigned char net_iid_network_information_statics[16];
/* Azimuth's INetworkInformationStatics, wrapped (the caller's reference is taken over). */
void net_netinfo_filter(void **statics);
#endif
