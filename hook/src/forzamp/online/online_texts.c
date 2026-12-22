/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The overlay's words for an Infinity Launcher start (docs/contracts/MOD_OVERLAY.md 3.2): the ForzaMP launcher's catalog
   entries (i18n/en.json, pt-BR.json) the in-game lobby, invites and toasts use, in the game's language as lang.c tells it.
   Each text is already the inside of a JSON string: the sources stay ASCII, a non-ASCII letter is a JSON \u escape, which
   the overlay's reader turns into UTF-8. {name}, {n} and {total} are filled by jw_text. No game is named here (the game's own
   name comes from its profile row). */
#include "online_internal.h"
#include "../forzamp.h"

typedef struct {
    const char *en, *pt;
} OnText;

static const OnText on_texts[T_TEXT_COUNT] = {
    [T_TITLE] = {"ForzaMP", "ForzaMP"},
    [T_GAME] = {"Game", "Jogo"},
    [T_LOBBY] = {"Lobby", "Sala"},
    [T_BACK_TO_GAME] = {"Back to Game", "Voltar ao jogo"},
    [T_OK] = {"OK", "OK"},
    [T_BACK] = {"Back", "Voltar"},
    [T_CANCEL] = {"Cancel", "Cancelar"},
    [T_SELECT] = {"Select", "Selecionar"},
    [T_INVITE] = {"Invite", "Convidar"},
    [T_TYPE_HINT] = {"Typing here needs a keyboard for now", "Por enquanto, digitar aqui precisa de um teclado"},
    [T_PLAYING_ON] = {"Playing on {name}", "Jogando em {name}"},
    [T_PLAYING_OFFLINE] = {"Not connected to the server", "Sem conex\\u00e3o com o servidor"},
    [T_COUNT] = {"{n} of {total} players", "{n} de {total} jogadores"},
    [T_COUNT_OPEN] = {"{n} players", "{n} jogadores"},
    [T_PRIVATE] = {"Private lobby", "Sala privada"},
    [T_OPEN] = {"Open lobby", "Sala aberta"},
    [T_YOU] = {"You", "Voc\\u00ea"},
    [T_INVITE_FRIENDS] = {"Invite Friends", "Convidar Amigos"},
    [T_NONE] = {"Not in a lobby", "Fora de uma sala"},
    [T_NOT_IN] = {"You're not in a lobby. Lobbies are made and found in the game, in its own online menus.",
                  "Voc\\u00ea n\\u00e3o est\\u00e1 em um lobby. Lobbies s\\u00e3o criados e encontrados no jogo, nos menus online "
                  "dele."},
    [T_PIN] = {"Lobby PIN", "PIN da sala"},
    [T_PIN_CAPTION] = {"Give it to your friends: they open this page, choose Join with a PIN and type it.",
                       "Passe para seus amigos: eles abrem esta p\\u00e1gina, escolhem Entrar com PIN e digitam."},
    [T_JOIN_PIN] = {"Join with a PIN", "Entrar com PIN"},
    [T_JOIN_PIN_TITLE] = {"Join a private lobby", "Entrar em uma sala privada"},
    [T_JOIN_PIN_BODY] = {"Type the 6-digit PIN. The players in the lobby see it on their Lobby page.",
                         "Digite o PIN de 6 d\\u00edgitos. Quem est\\u00e1 na sala v\\u00ea o PIN na p\\u00e1gina Sala."},
    [T_JOIN_PIN_YES] = {"Join", "Entrar"},
    [T_ERASE] = {"Backspace", "Apagar"},
    [T_LEAVE] = {"Leave Lobby", "Sair da Sala"},
    [T_LEAVE_TITLE] = {"Leave the lobby?", "Sair da sala?"},
    [T_LEAVE_BODY] = {"You give up your seat in this lobby.", "Voc\\u00ea deixa sua vaga nesta sala."},
    [T_LEAVE_BODY_PRIVATE] = {"You give up your seat. To come back, you need the lobby's PIN, a new invite or the leader's OK.",
                              "Voc\\u00ea deixa sua vaga. Para voltar, precisa do PIN da sala, de um novo convite ou do OK do "
                              "l\\u00edder."},
    [T_LEAVE_BODY_LEADER] = {"You give up your seat, and the player seated longest leads the lobby. To come back, you need the "
                             "lobby's PIN, a new invite or their OK.",
                             "Voc\\u00ea deixa sua vaga, e quem est\\u00e1 h\\u00e1 mais tempo na sala passa a lider\\u00e1-la. "
                             "Para voltar, precisa do PIN da sala, de um novo convite ou do OK dessa pessoa."},
    [T_LEAVE_YES] = {"Leave", "Sair"},
    [T_LOAD_GAME] = {"Load your game to access lobbies.", "Carregue sua partida para acessar os lobbies."},
    [T_WHY_NO_LOBBY] = {"Join a lobby in the game to invite friends", "Entre em um lobby no jogo para convidar amigos"},
    [T_WHY_NOT_LEADER] = {"Only the lobby leader can invite", "S\\u00f3 o l\\u00edder do lobby pode convidar"},
    [T_INV_TITLE] = {"Invite Players", "Convidar Jogadores"},
    [T_INV_SUBTITLE] = {"To your lobby", "Para o seu lobby"},
    [T_INV_EMPTY] = {"No friends to invite yet", "Nenhum amigo para convidar ainda"},
    [T_INV_SEARCH] = {"Search by gamertag", "Buscar por gamertag"},
    [T_INV_NO_MATCH] = {"No friend with that gamertag", "Nenhum amigo com essa gamertag"},
    [T_PILL_INVITE] = {"Invite", "Convidar"},
    [T_PILL_INVITED] = {"Invited", "Convidado"},
    [T_PILL_SENDING] = {"Inviting\\u2026", "Convidando\\u2026"},
    [T_PILL_IN_LOBBY] = {"In lobby", "No lobby"},
    [T_PILL_NO_LOBBY] = {"No lobby", "Sem lobby"},
    [T_ONLINE] = {"Online", "Online"},
    [T_TOAST_TITLE] = {"{name} invites you to play", "{name} convida voc\\u00ea para jogar"},
    [T_SECONDS] = {"{n} s", "{n} s"},
    [T_HOLD] = {"Hold", "Segure"},
    [T_TO_ACCEPT] = {"to accept", "para aceitar"},
    [T_TO_DECLINE] = {"to decline", "para recusar"},
    [T_NEXT] = {"Next in line", "Pr\\u00f3ximo da fila"},
    [T_ACT_FREEROAM] = {"Free Roam", "Free Roam"},
    [T_ACT_CARMEET] = {"Car Meet", "Car Meet"},
    [T_ACT_ROADTRIP] = {"Road Trip", "Road Trip"},
    [T_ACT_RACE] = {"Race", "Corrida"},
    [T_ACT_PRIVATE] = {"Private lobby", "Lobby privado"},
    [T_ELSEWHERE] = {"{name} is inviting you to play", "{name} est\\u00e1 convidando voc\\u00ea para jogar"},
    [T_ELSEWHERE_SERVER] = {"{name} is inviting you to play on another server",
                            "{name} est\\u00e1 convidando voc\\u00ea para jogar em outro servidor"},
    [T_INVITE_SENT] = {"Invite sent to {name}", "Convite enviado para {name}"},
    [T_INVITE_FULL] = {"This lobby has no free seat for another invite", "Este lobby n\\u00e3o tem vaga livre para outro convite"},
    [T_INVITE_PENDING_LIMIT] = {"Too many invites are waiting for an answer. Try again shortly",
                                "H\\u00e1 convites demais aguardando resposta. Tente de novo em instantes"},
    [T_INVITE_NOT_FRIEND] = {"That player isn't on your friends list",
                             "Esse jogador n\\u00e3o est\\u00e1 na sua lista de amigos"},
    [T_INVITE_FAILED] = {"Couldn't send the invite, try again shortly",
                         "N\\u00e3o foi poss\\u00edvel enviar o convite, tente de novo em instantes"},
    [T_INVITE_BARRED] = {"That player was removed from this lobby and can't come back while it lasts",
                         "Esse jogador foi removido deste lobby e n\\u00e3o pode voltar enquanto ele durar"},
    [T_INVITE_EXPIRED] = {"That invite expired. Ask for a new one", "Esse convite expirou. Pe\\u00e7a um novo"},
    [T_INVITE_LOBBY_FULL] = {"That lobby is full", "Esse lobby est\\u00e1 cheio"},
    [T_INVITE_CLOSED] = {"That lobby closed", "Esse lobby fechou"},
    [T_INVITE_JOIN_FAILED] = {"Couldn't join the lobby, try again shortly",
                              "N\\u00e3o foi poss\\u00edvel entrar no lobby, tente de novo em instantes"},
    [T_PIN_UNKNOWN] = {"No lobby has that PIN. Check the digits with your friend.",
                       "Nenhum lobby tem esse PIN. Confira os d\\u00edgitos com seu amigo."},
    [T_PIN_DIGITS] = {"A lobby PIN has 6 digits", "O PIN do lobby tem 6 d\\u00edgitos"},
    [T_PIN_FULL] = {"That lobby is full", "Esse lobby est\\u00e1 cheio"},
    [T_PIN_BARRED] = {"You were removed from that lobby, so you can't go back to it",
                      "Voc\\u00ea foi removido desse lobby e n\\u00e3o pode voltar a ele"},
    [T_PIN_GAME] = {"That PIN is for a lobby of another game", "Esse PIN \\u00e9 de um lobby de outro jogo"},
    [T_PIN_NOT_SERVED] = {"This game has no private lobbies in ForzaMP yet",
                          "Este jogo ainda n\\u00e3o tem lobbies privados no ForzaMP"},
    [T_PIN_IN_PRIVATE] = {"Leave your private lobby first, then join with a PIN",
                          "Saia do seu lobby privado primeiro e depois entre com o PIN"},
    [T_PIN_FAILED] = {"Couldn't join with that PIN. Try again.", "N\\u00e3o foi poss\\u00edvel entrar com esse PIN. Tente de novo."},
    [T_TOO_MANY] = {"Too many tries. Wait a moment, then try again.",
                    "Tentativas demais. Espere um pouco e tente de novo."},
    [T_MOVE_STARTED] = {"Joining the lobby: the game is finding its session",
                        "Entrando no lobby: o jogo est\\u00e1 procurando a sess\\u00e3o"},
    [T_MOVE_INVITE] = {"Joining the private lobby: the game is finding its session",
                       "Entrando no lobby privado: o jogo est\\u00e1 procurando a sess\\u00e3o"},
    [T_MOVE_MANUAL] = {"Seat saved. Choose the lobby's online mode in the game's menu to join.",
                       "Vaga guardada. Escolha o modo online do lobby no menu do jogo para entrar."},
    [T_MOVE_IN_EVENT] = {"Seat saved. Finish or leave the event, then join from the game's online menu.",
                         "Vaga guardada. Termine ou saia do evento e entre pelo menu online do jogo."},
    [T_MOVE_NOT_READY] = {"Seat saved. Once the game is ready, join from its online menu.",
                          "Vaga guardada. Quando o jogo estiver pronto, entre pelo menu online dele."},
    [T_MOVE_FAILED] = {"The game didn't move by itself. Join from the game's online menu.",
                       "O jogo n\\u00e3o entrou sozinho. Entre pelo menu online do jogo."},
    [T_LEFT] = {"Left the lobby", "Voc\\u00ea saiu do lobby"},
    [T_LEFT_SOLO] = {"Left the lobby: the game goes back to single player",
                     "Voc\\u00ea saiu do lobby: o jogo volta para o modo solo"},
    [T_LEFT_MANUAL] = {"Left the lobby. Choose single player in the game's pause menu.",
                       "Voc\\u00ea saiu do lobby. Escolha o modo solo no menu de pausa do jogo."},
    [T_LEAVE_FAILED] = {"Couldn't leave the lobby, try again shortly",
                        "N\\u00e3o foi poss\\u00edvel sair do lobby, tente de novo em instantes"},
    [T_NOT_SEATED] = {"Load your game to access lobbies.", "Carregue sua partida para acessar os lobbies."},
    [T_DECLINE_FAILED] = {"Couldn't decline the invite, try again shortly",
                          "N\\u00e3o foi poss\\u00edvel recusar o convite, tente de novo em instantes"},
    /* the queue place the hook keeps while the game plays offline (online_session.c, MOD_ONLINE.md 3.9) */
    [T_QUEUE_PLACE] = {"The server is full: you're number {n} in the queue. Playing offline meanwhile",
                       "O servidor est\\u00e1 cheio: voc\\u00ea \\u00e9 o n\\u00famero {n} na fila. Jogando offline enquanto isso"},
    [T_QUEUE_SEAT] = {"A seat is free! Close the game and start it again from Infinity Launcher to play online (held for {n} min)",
                      "Uma vaga est\\u00e1 livre! Feche o jogo e inicie de novo pelo Infinity Launcher para jogar online "
                      "(reservada por {n} min)"},
    [T_QUEUE_LOST] = {"You're no longer in the server's queue. Start the game again from Infinity Launcher to queue again",
                      "Voc\\u00ea n\\u00e3o est\\u00e1 mais na fila do servidor. Inicie o jogo de novo pelo Infinity Launcher "
                      "para entrar na fila outra vez"},
    [T_QUEUE_RELEASED] = {"The free seat went to the next player in the queue. Start the game again from Infinity Launcher to "
                          "queue again",
                          "A vaga livre passou para o pr\\u00f3ximo jogador da fila. Inicie o jogo de novo pelo Infinity "
                          "Launcher para entrar na fila outra vez"},
};

const char *fi_on_text(FiOnText id) {
    if ((unsigned)id >= T_TEXT_COUNT || !on_texts[id].en) return "";
    return azimuth_lang_portuguese() ? on_texts[id].pt : on_texts[id].en;
}

const char *fi_on_activity_text(const char *activity) {
    static const struct {
        const char *activity;
        FiOnText text;
    } activities[] = {{"freeroam", T_ACT_FREEROAM}, {"free_roam", T_ACT_FREEROAM}, {"carmeet", T_ACT_CARMEET},
                      {"roadtrip", T_ACT_ROADTRIP}, {"road_trip", T_ACT_ROADTRIP}, {"race", T_ACT_RACE},
                      {"private", T_ACT_PRIVATE}};
    for (unsigned i = 0; i < ARRAY_COUNT(activities); ++i) {
        if (fi_on_same(activity, activities[i].activity)) return fi_on_text(activities[i].text);
    }
    return "";
}
