/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_answers.c: answers given in the hook. Each answer: 1 when it answered (status, headers and body set), else 0
   and the request goes on. */
#ifndef FI_NET_ANSWERS_H
#define FI_NET_ANSWERS_H
#include "net_request.h"

int net_answer_without_profile(NetRequest *request);
int net_answer_foreign(NetRequest *request);
/* Notes a livery call (launcher session); never answers. */
int net_answer_livery(NetRequest *request);
int net_hold_progress(NetRequest *request);
int net_answer_backoff(NetRequest *request);
/* After a forwarded answer: a NOT_SERVED one starts (or renews) its call's backoff. */
void net_backoff_note(NetRequest *request);
/* After an answer: a found ticket status only with the launcher's seat (ticket_guard.c). */
void net_ticket_guard(NetRequest *request);
#endif
