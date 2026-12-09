/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* One sent request on its own thread (net_worker.h), in this order: the session writes' and tickets' notes, the answers
   given here, the forward, the ticket guard and the seat watch, the livery note, the capture, the log lines, then exactly one final
   callback to the game. */
#include "net_worker.h"
#include "../forzamp.h"
#include "net_buffer.h"
#include "net_config.h"
#include "net_capture.h"
#include "net_answers.h"
#include "net_forward.h"
#include "net_xhr.h"

DWORD WINAPI net_worker(void *parameter) {
    NetRequest *request = parameter;
    HRESULT error = FAILED(request->send_error) ? request->send_error : NET_OFFLINE_ERROR;
    int held_off = 0; /* a request Send could not take: answered with its error here, never forwarded */
    net_trace(request, "worker", 0, 0);
    if (FAILED(request->send_error)) {
        held_off = 1; /* Send could not take it (its body): OnError(send_error), nothing forwarded */
    } else if (net_mode == NET_MODE_PROXY && !request->aborted) {

        /* the game's own matchmaking ticket (one of the row's hoppers): a new search for the ticket guard (T34); a car
           meet's, what it asks for, in the log (no identity) */
        int hopper = fi_launch_free_roam_request(buffer_wide(&request->method), buffer_wide(&request->url));
        if (hopper == FI_HOPPER_CAR_MEET) {
            fi_carmeet_ticket_log(request->request_body.data, request->request_body.size);
        }
        if (hopper && fi_launch_protocol()) fi_ticket_guard_search((unsigned)hopper - 1);
        /* T-L6, W7b: the game's session writes, in the log (forwarded as they are) */
        fi_launch_private_create(buffer_wide(&request->method), buffer_wide(&request->url), request->request_body.data,
                                 request->request_body.size);
        /* T34: a leave of the target a found ticket named, in the log (read only) */
        fi_ticket_guard_request(buffer_wide(&request->method), buffer_wide(&request->url), request->request_body.data,
                                request->request_body.size);
    }
    int answered = !held_off && net_mode == NET_MODE_PROXY && !request->aborted &&
                   (net_answer_without_profile(request) || net_answer_foreign(request) || net_answer_livery(request) ||
                    net_hold_progress(request) || net_answer_backoff(request) ||
                    net_forward_bounded(request, &error));
    if (answered && net_mode == NET_MODE_PROXY && !request->aborted) {
        net_ticket_guard(request); /* T34: a found ticket only with the launcher's seat */
        /* W1: a matchmaking ticket's answer, or a server-made session's write: the launcher's seat asked every second */
        fi_launch_seat_watch(buffer_wide(&request->method), buffer_wide(&request->url));
    }
    if (request->aborted) {
        answered = 0;
        error = E_ABORT;
    }
    if (answered && net_mode == NET_MODE_PROXY && fi_launch_protocol() && fi_game_ops()->livery_answer) {
        fi_game_ops()->livery_answer(buffer_wide(&request->request_headers), request->request_body.data, request->request_body.size,
                        (unsigned)request->status, request->response_body.data, request->response_body.size);
    }
    net_capture(request, answered, error);
    /* what matchmaking and the session directory answered, in forzamp.log (read only) */
    int family = fi_netobs_family(buffer_wide(&request->url), request->url.size / sizeof(wchar_t));
    if (family) {
        fi_netobs_answer(family, request->id, buffer_wide(&request->method), request->method.size / sizeof(wchar_t),
                         buffer_wide(&request->url), request->url.size / sizeof(wchar_t), answered,
                         (unsigned)request->status, error, request->response_body.data, request->response_body.size);
    }
    net_log_xtsw(request, answered, error); /* 4.0 debug: a game-services xtsw answer's line */
    /* Take the callback out of the request: msxml6 drops it after the final
       notification, and XSAPI's callback owns the request (cycle otherwise). */
    XhrCallback *callback = InterlockedExchangePointer((void *volatile *)&request->callback, NULL);
    net_trace(request, !callback ? "result: no callback left" : answered ? "result: response" : "result: OnError", 1,
              answered ? (HRESULT)request->status : error);
    if (callback) {
        if (!answered) {
            callback->lpVtbl->OnError(callback, request, error);
        } else {
            callback->lpVtbl->OnHeadersAvailable(callback, request, request->status,
                                                 buffer_wide(&request->status_text));
            if (request->custom_stream) {
                SequentialStream *custom = request->custom_stream;
                if (!net_write_all(custom, request->response_body.data,
                                   request->response_body.size)) {
                    callback->lpVtbl->OnError(callback, request, E_FAIL);
                } else {
                    callback->lpVtbl->OnDataAvailable(callback, request, custom);
                    callback->lpVtbl->OnResponseReceived(callback, request, custom);
                }
            } else {
                SequentialStream *stream = memory_stream_create(&request->response_body);
                if (!stream) {
                    callback->lpVtbl->OnError(callback, request, E_OUTOFMEMORY);
                } else {
                    callback->lpVtbl->OnDataAvailable(callback, request, stream);
                    callback->lpVtbl->OnResponseReceived(callback, request, stream);
                    stream->lpVtbl->Release(stream);
                }
            }
        }
        callback->lpVtbl->Release(callback);
    }
    net_request_release(request);
    return 0;
}
