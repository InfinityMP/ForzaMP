//! The built-in privacy policy (SEAT_API.md §6.4): English, then the same text in pt-BR, adapted
//! from MKWMP's `privacy-default.md`. A Rust file because `server/` holds code only (the export
//! audit); the served bytes are exactly this string.

/// The Markdown served by `GET /privacy` when `privacy.md` is absent.
pub const TEXT: &str = r##"# Privacy policy

This is the default policy of a ForzaMP server. The person who hosts this server runs it, not
the game's publishers and not the ForzaMP project, and should replace this text with their own
(`privacy.md` in the data folder).

## Who can use it

Only people 18 or older.

## What the server keeps

You sign in with your Infinity account, which the Infinity network keeps: its own policy covers it.
This server keeps in its database your **gamertag** and **account id**, for each game a **player id
(XUID) and a profile id**, when you first and last signed in here, **a keyed hash of the last IP
address you used, for bans** (the address itself is never stored), **which of your friends also
played here**, what you save and share in the games, and any **report** you file about another
player (who, why, what you wrote, when, and the host's note once it is reviewed). It doesn't ask for
your email, real name, age or payment details.

## What it only holds while it runs

Who is online and playing, the game lobbies and their seats, and rate-limit counters keyed by the
hash of your IP address. They are in memory and gone when the server restarts.

## Logs

The server's logs carry no IP address.

## Who sees what

Your friends see whether you're playing, online or offline. Players in your lobby see your
gamertag, and the game connects the players of a lobby to each other, so they may see your IP
address, as in any online game. Only the host sees reports.

## How long it is kept

What this server keeps of you never expires: it stays until you delete it or the host does. Reports
are deleted 90 days after they are filed.

## Your choices

Deleting your data on this server in the launcher removes all of the above here, and nothing of your
Infinity account. The game data your friends' lobbies share with you is kept on your own PC, never
on this server.

---

# Política de privacidade

Esta é a política padrão de um servidor ForzaMP. Quem hospeda este servidor é quem o mantém, não
as publicadoras do jogo nem o projeto ForzaMP, e deve trocar este texto pelo seu
(`privacy.md` na pasta de dados).

## Quem pode usar

Só pessoas com 18 anos ou mais.

## O que o servidor guarda

Você entra com sua conta Infinity, que a rede Infinity guarda: a política dela cobre a conta. Este
servidor guarda no banco de dados sua **gamertag** e o **id da sua conta**, para cada jogo um **id de
jogador (XUID) e um id de perfil**, quando você entrou aqui pela primeira e pela última vez, **um
hash com chave do último endereço IP que você usou, para banimentos** (o endereço em si nunca é
guardado), **quais dos seus amigos também jogaram aqui**, o que você salva e compartilha nos jogos, e
qualquer **denúncia** que você fizer sobre outro jogador (quem, por quê, o que você escreveu, quando,
e a nota do responsável depois da análise). Ele não pede seu e-mail, nome real, idade ou dados de
pagamento.

## O que ele só mantém enquanto roda

Quem está online e jogando, os lobbies do jogo e suas vagas, e contadores de limite de uso
indexados pelo hash do seu endereço IP. Ficam na memória e somem quando o servidor reinicia.

## Logs

Os logs do servidor não contêm endereço IP.

## Quem vê o quê

Seus amigos veem se você está jogando, online ou offline. Os jogadores do seu lobby veem sua
gamertag, e o jogo conecta os jogadores de um lobby entre si, então eles podem ver seu endereço IP,
como em qualquer jogo online. Só o responsável pelo servidor vê as denúncias.

## Por quanto tempo é guardado

O que este servidor guarda de você não expira: fica até você ou o responsável excluir. As denúncias
são apagadas 90 dias depois de feitas.

## Suas escolhas

Excluir seus dados deste servidor no launcher remove tudo isso daqui, e nada da sua conta Infinity.
Os dados de jogo que os lobbies dos seus amigos compartilham com você ficam no seu próprio PC, nunca
neste servidor.
"##;
