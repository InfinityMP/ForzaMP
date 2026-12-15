//! The built-in privacy policy (SEAT_API.md §6.4): English, then the same text in pt-BR, adapted
//! from MKWMP's `privacy-default.md`. A Rust file because `server/` holds code only (the export
//! audit); the served bytes are exactly this string.

/// The Markdown served by `GET /privacy` when `FI_LOBBY_PRIVACY_FILE` is unset.
pub const TEXT: &str = r##"# Privacy policy

This is the default policy of a ForzaMP server. The person who hosts this server runs it, not
the game's publishers and not the ForzaMP project, and should replace this text with their own
(`FI_LOBBY_PRIVACY_FILE`).

## Who can use it

Only people 18 or older.

## What the server keeps

In its database: your **gamertag**, a **peppered hash of your PIN** (the PIN itself is never
stored), for each game a **player id (XUID) and a profile id**, when you registered and last used
your gamertag, **a keyed hash of the IP addresses you used, for bans and sign-in protection** (the
addresses themselves are never stored), when you accepted this policy, your **friends and friend
requests**, and any **report** you file about another player (who, why, what you wrote, when, and
the host's note once it is reviewed). It doesn't ask for your email, real name, age or payment
details.

Some servers let you sign in with an account kept elsewhere, at an Identity Provider. Such a server
keeps your **account id** there instead of a PIN hash, and which of your friends there also played
here. The provider's own policy covers the account itself.

## What it only holds while it runs

Who is online and playing, the game lobbies and their seats, and rate-limit counters keyed by the
hash of your IP address. They are in memory and gone when the server restarts.

## Logs

The server's logs carry no IP address and no PIN.

## Who sees what

Your friends see whether you're playing, online or offline. Players in your lobby see your
gamertag, and the game connects the players of a lobby to each other, so they may see your IP
address, as in any online game. Only the host sees reports.

## How long it is kept

Gamertags never expire: yours stays until you delete it or the host releases it. Reports are
deleted 90 days after they are filed.

## Your choices

Deleting your profile in the launcher removes your gamertag, PIN hash, player and profile ids,
friends and the reports you filed. You can withdraw your consent to this policy in the launcher;
friends, reports and online play then wait until you accept again. The game data your friends'
lobbies share with you is kept on your own PC, never on this server.

## Changes

When this text changes, the launcher asks you to accept it again.

---

# Política de privacidade

Esta é a política padrão de um servidor ForzaMP. Quem hospeda este servidor é quem o mantém, não
as publicadoras do jogo nem o projeto ForzaMP, e deve trocar este texto pelo seu
(`FI_LOBBY_PRIVACY_FILE`).

## Quem pode usar

Só pessoas com 18 anos ou mais.

## O que o servidor guarda

No banco de dados: sua **gamertag**, um **hash com pepper do seu PIN** (o PIN em si nunca é
guardado), para cada jogo um **id de jogador (XUID) e um id de perfil**, quando você registrou e
usou sua gamertag pela última vez, **um hash com chave dos endereços IP que você usou, para
banimentos e proteção do login** (os endereços em si nunca são guardados), quando você aceitou esta
política, seus **amigos e pedidos de amizade**, e qualquer **denúncia** que você fizer sobre outro
jogador (quem, por quê, o que você escreveu, quando, e a nota do responsável depois da análise).
Ele não pede seu e-mail, nome real, idade ou dados de pagamento.

Alguns servidores deixam você entrar com uma conta guardada em outro lugar, em um Provedor de
Identidade. Um servidor assim guarda o **id da sua conta** lá em vez do hash do PIN, e quais dos seus
amigos de lá também jogaram aqui. A política do próprio provedor cobre a conta em si.

## O que ele só mantém enquanto roda

Quem está online e jogando, os lobbies do jogo e suas vagas, e contadores de limite de uso
indexados pelo hash do seu endereço IP. Ficam na memória e somem quando o servidor reinicia.

## Logs

Os logs do servidor não contêm endereço IP nem PIN.

## Quem vê o quê

Seus amigos veem se você está jogando, online ou offline. Os jogadores do seu lobby veem sua
gamertag, e o jogo conecta os jogadores de um lobby entre si, então eles podem ver seu endereço IP,
como em qualquer jogo online. Só o responsável pelo servidor vê as denúncias.

## Por quanto tempo é guardado

Gamertags não expiram: a sua fica até você excluí-la ou o responsável liberá-la. As denúncias são
apagadas 90 dias depois de feitas.

## Suas escolhas

Excluir seu perfil no launcher remove sua gamertag, o hash do PIN, os ids de jogador e de perfil,
os amigos e as denúncias que você fez. Você pode retirar seu aceite desta política no launcher;
amigos, denúncias e o jogo online esperam até você aceitar de novo. Os dados de jogo que os lobbies
dos seus amigos compartilham com você ficam no seu próprio PC, nunca neste servidor.

## Mudanças

Quando este texto mudar, o launcher pede que você o aceite de novo.
"##;
