// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0 toasts: the answer of the ForzaMP launcher's GET /local/v1/toasts (the
// launcher's docs/contracts/LAUNCHER_API.md "In-game toasts"), read into what the overlay draws. Header only, no Windows and
// no ImGui, so a host-side test reads the same bytes the same way.
//
// The answer: {seq, toasts:[{id, kind, title, body, icon, expiresInMs, stayMs, invite:{from, initials, disc, activity,
// holdProgress, takesY, top, notice, padGlyph}|null}], suppress:["y","f6"], text:{hold, toAccept, next, seconds}, palette:{role:
// "#AARRGGBB"}}. The launcher decides everything; unknown keys are ignored, a missing one keeps its default.
#pragma once

#include <cstdint>
#include <cstdlib>
#include <string>
#include <utility>
#include <vector>

namespace fi::v4 {

// ---------------------------------------------------------------- a small JSON reader (UTF-8 in, UTF-8 out)
struct Json {
    enum class Type : uint8_t { Null, Bool, Number, String, Array, Object };
    Type type = Type::Null;
    bool boolean = false;
    double number = 0;
    std::string text;
    std::vector<Json> items;                          // Array
    std::vector<std::pair<std::string, Json>> fields; // Object, in order

    const Json *Get(const char *key) const {
        if (type != Type::Object) return nullptr;
        for (const auto &f : fields)
            if (f.first == key) return &f.second;
        return nullptr;
    }
    std::string Str(const char *key, const char *fallback = "") const {
        const Json *v = Get(key);
        return v && v->type == Type::String ? v->text : std::string(fallback);
    }
    double Num(const char *key, double fallback = 0) const {
        const Json *v = Get(key);
        return v && v->type == Type::Number ? v->number : fallback;
    }
    bool Bool(const char *key, bool fallback = false) const {
        const Json *v = Get(key);
        return v && v->type == Type::Bool ? v->boolean : fallback;
    }
};

class JsonReader {
  public:
    // false: not JSON (or nested deeper than 32, or more than 1 MB)
    static bool Parse(const char *data, size_t size, Json &out) {
        if (size > (1u << 20)) return false;
        JsonReader r(data, size);
        r.Space();
        if (!r.Value(out, 0)) return false;
        r.Space();
        return r.at_ == r.end_;
    }

  private:
    JsonReader(const char *data, size_t size) : at_(data), end_(data + size) {}
    const char *at_, *end_;

    void Space() {
        while (at_ < end_ && (*at_ == ' ' || *at_ == '\t' || *at_ == '\r' || *at_ == '\n')) ++at_;
    }
    bool Word(const char *w) {
        size_t n = 0;
        while (w[n]) ++n;
        if (static_cast<size_t>(end_ - at_) < n) return false;
        for (size_t i = 0; i < n; ++i)
            if (at_[i] != w[i]) return false;
        at_ += n;
        return true;
    }
    static void Utf8(std::string &out, uint32_t c) {
        if (c < 0x80) {
            out += static_cast<char>(c);
        } else if (c < 0x800) {
            out += static_cast<char>(0xC0 | (c >> 6));
            out += static_cast<char>(0x80 | (c & 0x3F));
        } else if (c < 0x10000) {
            out += static_cast<char>(0xE0 | (c >> 12));
            out += static_cast<char>(0x80 | ((c >> 6) & 0x3F));
            out += static_cast<char>(0x80 | (c & 0x3F));
        } else {
            out += static_cast<char>(0xF0 | (c >> 18));
            out += static_cast<char>(0x80 | ((c >> 12) & 0x3F));
            out += static_cast<char>(0x80 | ((c >> 6) & 0x3F));
            out += static_cast<char>(0x80 | (c & 0x3F));
        }
    }
    bool Hex4(uint32_t &c) {
        if (end_ - at_ < 4) return false;
        c = 0;
        for (int i = 0; i < 4; ++i) {
            const char h = *at_++;
            c <<= 4;
            if (h >= '0' && h <= '9') c |= static_cast<uint32_t>(h - '0');
            else if (h >= 'a' && h <= 'f') c |= static_cast<uint32_t>(h - 'a' + 10);
            else if (h >= 'A' && h <= 'F') c |= static_cast<uint32_t>(h - 'A' + 10);
            else return false;
        }
        return true;
    }
    bool String(std::string &out) {
        if (at_ >= end_ || *at_ != '"') return false;
        ++at_;
        while (at_ < end_) {
            const char c = *at_++;
            if (c == '"') return true;
            if (static_cast<unsigned char>(c) < 0x20) return false;
            if (c != '\\') {
                out += c;
                continue;
            }
            if (at_ >= end_) return false;
            const char e = *at_++;
            switch (e) {
            case '"': out += '"'; break;
            case '\\': out += '\\'; break;
            case '/': out += '/'; break;
            case 'b': out += '\b'; break;
            case 'f': out += '\f'; break;
            case 'n': out += '\n'; break;
            case 'r': out += '\r'; break;
            case 't': out += '\t'; break;
            case 'u': {
                uint32_t c1 = 0;
                if (!Hex4(c1)) return false;
                if (c1 >= 0xD800 && c1 <= 0xDBFF) { // a surrogate pair
                    uint32_t c2 = 0;
                    if (!Word("\\u") || !Hex4(c2) || c2 < 0xDC00 || c2 > 0xDFFF) return false;
                    c1 = 0x10000 + ((c1 - 0xD800) << 10) + (c2 - 0xDC00);
                } else if (c1 >= 0xDC00 && c1 <= 0xDFFF) {
                    return false;
                }
                Utf8(out, c1);
                break;
            }
            default: return false;
            }
        }
        return false;
    }
    bool Value(Json &out, int depth) {
        if (depth > 32 || at_ >= end_) return false;
        const char c = *at_;
        if (c == '{') {
            ++at_;
            out.type = Json::Type::Object;
            Space();
            if (at_ < end_ && *at_ == '}') { ++at_; return true; }
            for (;;) {
                Space();
                std::pair<std::string, Json> f;
                if (!String(f.first)) return false;
                Space();
                if (at_ >= end_ || *at_++ != ':') return false;
                Space();
                if (!Value(f.second, depth + 1)) return false;
                out.fields.push_back(std::move(f));
                Space();
                if (at_ >= end_) return false;
                if (*at_ == ',') { ++at_; continue; }
                if (*at_ == '}') { ++at_; return true; }
                return false;
            }
        }
        if (c == '[') {
            ++at_;
            out.type = Json::Type::Array;
            Space();
            if (at_ < end_ && *at_ == ']') { ++at_; return true; }
            for (;;) {
                Space();
                Json item;
                if (!Value(item, depth + 1)) return false;
                out.items.push_back(std::move(item));
                Space();
                if (at_ >= end_) return false;
                if (*at_ == ',') { ++at_; continue; }
                if (*at_ == ']') { ++at_; return true; }
                return false;
            }
        }
        if (c == '"') { out.type = Json::Type::String; return String(out.text); }
        if (Word("true")) { out.type = Json::Type::Bool; out.boolean = true; return true; }
        if (Word("false")) { out.type = Json::Type::Bool; return true; }
        if (Word("null")) return true;
        if (c == '-' || (c >= '0' && c <= '9')) {
            char buffer[64];
            size_t n = 0;
            while (at_ < end_ && n + 1 < sizeof(buffer) &&
                   ((*at_ >= '0' && *at_ <= '9') || *at_ == '-' || *at_ == '+' || *at_ == '.' || *at_ == 'e' || *at_ == 'E'))
                buffer[n++] = *at_++;
            buffer[n] = 0;
            char *stop = nullptr;
            out.type = Json::Type::Number;
            out.number = std::strtod(buffer, &stop);
            return stop == buffer + n && n > 0;
        }
        return false;
    }
};

// ---------------------------------------------------------------- what the launcher shows
struct Invite {
    std::string from, initials, activity;
    uint32_t disc = 0xFF2F6BFF; // 0xAARRGGBB
    float hold = 0;             // the launcher's own reading of the pads (0..1)
    bool takes_y = false;       // the hold is Y's (and F6's): this is the top accept toast
    bool top = false, notice = false, pad_glyph = true;
};

struct Toast {
    std::string id, kind, title, body, icon;
    int64_t expires_in_ms = 0; // from the answer's arrival
    int64_t stay_ms = 0;
    bool invite = false;
    Invite inv;
};

struct Palette {
    // 0xAARRGGBB, the launcher's dark theme until it says otherwise
    uint32_t toast = 0xFF4E4E55, rule = 0xFF5E5E64, accent = 0xFF5CB8FF, good = 0xFF3DD27A, warn = 0xFFFFB933, bad = 0xFFFF6B61,
             text = 0xFFF3F3F3, text_muted = 0xFFB1B1B6, track = 0xFF646469, glyph = 0xFFF3F3F3, on_glyph = 0xFF2A2A2D,
             on_accent = 0xFF0F1A26, surface = 0xFF434349;
};

struct Words {
    std::string hold = "Hold", to_accept = "to accept", next = "Next in line", seconds = "{n} s";
    std::string to_decline; // the X (F7) hold's words ("to decline"); "" when the answer offers no decline hold
};

struct Answer {
    uint64_t seq = 0;
    std::vector<Toast> toasts;
    bool suppress_y = false, suppress_f6 = false;
    bool suppress_x = false, suppress_f7 = false; // the top invite's decline hold: X (F7), kept from the game meanwhile
    Words words;
    Palette palette;
};

// "#AARRGGBB" (or "#RRGGBB"): true with the colour
inline bool ParseColour(const std::string &s, uint32_t &out) {
    if ((s.size() != 9 && s.size() != 7) || s[0] != '#') return false;
    uint32_t v = 0;
    for (size_t i = 1; i < s.size(); ++i) {
        const char h = s[i];
        v <<= 4;
        if (h >= '0' && h <= '9') v |= static_cast<uint32_t>(h - '0');
        else if (h >= 'a' && h <= 'f') v |= static_cast<uint32_t>(h - 'a' + 10);
        else if (h >= 'A' && h <= 'F') v |= static_cast<uint32_t>(h - 'A' + 10);
        else return false;
    }
    out = s.size() == 7 ? 0xFF000000u | v : v;
    return true;
}

// At most this many toasts are read (the launcher shows three invites and four toasts; a harness six kinds).
constexpr size_t kMaxToasts = 12;
constexpr size_t kMaxText = 512; // bytes of one text (longer: cut at a character boundary)

inline std::string Cut(std::string s) {
    if (s.size() <= kMaxText) return s;
    size_t n = kMaxText;
    while (n > 0 && (static_cast<unsigned char>(s[n]) & 0xC0) == 0x80) --n;
    s.resize(n);
    return s;
}

// false: not an answer this overlay reads (then nothing changes)
inline bool ParseAnswer(const char *data, size_t size, Answer &out) {
    Json root;
    if (!JsonReader::Parse(data, size, root) || root.type != Json::Type::Object) return false;
    const Json *seq = root.Get("seq");
    const Json *list = root.Get("toasts");
    if (!seq || seq->type != Json::Type::Number || seq->number < 0 || !list || list->type != Json::Type::Array) return false;
    Answer a;
    a.seq = static_cast<uint64_t>(seq->number);
    for (const Json &t : list->items) {
        if (a.toasts.size() >= kMaxToasts) break;
        if (t.type != Json::Type::Object) continue;
        Toast x;
        x.id = Cut(t.Str("id"));
        if (x.id.empty()) continue;
        x.kind = t.Str("kind", "info");
        x.title = Cut(t.Str("title"));
        x.body = Cut(t.Str("body"));
        x.icon = t.Str("icon");
        x.expires_in_ms = static_cast<int64_t>(t.Num("expiresInMs", 5000));
        x.stay_ms = static_cast<int64_t>(t.Num("stayMs", 5000));
        if (x.expires_in_ms < 0) x.expires_in_ms = 0;
        if (x.stay_ms < 1) x.stay_ms = 1;
        const Json *inv = t.Get("invite");
        if (inv && inv->type == Json::Type::Object) {
            x.invite = true;
            x.inv.from = Cut(inv->Str("from"));
            x.inv.initials = Cut(inv->Str("initials", "?"));
            x.inv.activity = Cut(inv->Str("activity"));
            ParseColour(inv->Str("disc"), x.inv.disc);
            const double hold = inv->Num("holdProgress");
            x.inv.hold = static_cast<float>(hold < 0 ? 0 : hold > 1 ? 1 : hold);
            x.inv.takes_y = inv->Bool("takesY");
            x.inv.top = inv->Bool("top");
            x.inv.notice = inv->Bool("notice");
            x.inv.pad_glyph = inv->Bool("padGlyph", true);
        }
        a.toasts.push_back(std::move(x));
    }
    if (const Json *keys = root.Get("suppress"); keys && keys->type == Json::Type::Array) {
        for (const Json &k : keys->items) {
            if (k.type != Json::Type::String) continue;
            if (k.text == "y") a.suppress_y = true;
            if (k.text == "f6") a.suppress_f6 = true;
            if (k.text == "x") a.suppress_x = true;
            if (k.text == "f7") a.suppress_f7 = true;
        }
    }
    if (const Json *w = root.Get("text"); w && w->type == Json::Type::Object) {
        a.words.hold = Cut(w->Str("hold", "Hold"));
        a.words.to_accept = Cut(w->Str("toAccept", "to accept"));
        a.words.next = Cut(w->Str("next", "Next in line"));
        a.words.seconds = Cut(w->Str("seconds", "{n} s"));
        a.words.to_decline = Cut(w->Str("toDecline"));
    }
    if (const Json *p = root.Get("palette"); p && p->type == Json::Type::Object) {
        struct Role { const char *name; uint32_t Palette::*field; };
        static const Role roles[] = {{"toast", &Palette::toast}, {"rule", &Palette::rule}, {"accent", &Palette::accent},
                                     {"good", &Palette::good}, {"warn", &Palette::warn}, {"bad", &Palette::bad},
                                     {"text", &Palette::text}, {"textMuted", &Palette::text_muted}, {"track", &Palette::track},
                                     {"glyph", &Palette::glyph}, {"onGlyph", &Palette::on_glyph}, {"onAccent", &Palette::on_accent},
                                     {"surface", &Palette::surface}};
        for (const Role &r : roles) ParseColour(p->Str(r.name), a.palette.*r.field);
    }
    out = std::move(a);
    return true;
}

// "{n} s" with n
inline std::string FormatSeconds(const std::string &format, int n) {
    std::string out;
    const std::string number = std::to_string(n);
    for (size_t i = 0; i < format.size(); ++i) {
        if (format.compare(i, 3, "{n}") == 0) {
            out += number;
            i += 2;
        } else {
            out += format[i];
        }
    }
    return out;
}

// The launcher's hold (InviteToasts.cs): the ring fills in 1.2 s while held and drains in 0.4 s; a hold that was already down
// when the toast came, or the one that just accepted, must be let go first; a frame counts as at most 0.1 s.
struct Hold {
    static constexpr float kFill = 1.2f, kDrain = 0.4f, kMaxStep = 0.1f;
    std::string id; // the toast it is for
    float progress = 0;
    bool armed = false;

    // true once: the hold on `top` filled (accept it). top empty: nothing to hold.
    bool Update(const std::string &top, bool held, float dt) {
        if (dt > kMaxStep) dt = kMaxStep;
        if (dt < 0) dt = 0;
        if (top.empty() || top != id) {
            id = top;
            progress = 0;
            armed = false; // a new toast needs a new press
            if (top.empty()) return false;
        }
        if (!held) {
            armed = true;
            progress -= dt / kDrain;
            if (progress < 0) progress = 0;
            return false;
        }
        if (!armed) return false;
        progress += dt / kFill;
        if (progress < 1) return false;
        progress = 0;
        armed = false; // the next toast needs a new press
        return true;
    }
};

} // namespace fi::v4
