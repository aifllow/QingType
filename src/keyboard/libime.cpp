#include <libime/core/userlanguagemodel.h>
#include <libime/pinyin/pinyincontext.h>
#include <libime/pinyin/pinyindictionary.h>
#include <libime/pinyin/pinyinime.h>
#include <cstring>

using namespace libime;

struct Session {
    std::unique_ptr<PinyinIME> ime;
    std::unique_ptr<PinyinContext> context;
};

extern "C" Session *sentence_new(unsigned nbest) noexcept try {
    auto dict = std::make_unique<PinyinDictionary>();
    dict->load(0, "/usr/share/libime/sc.dict", PinyinDictFormat::Binary);
    auto model = std::make_unique<UserLanguageModel>("/usr/lib/x86_64-linux-gnu/libime/zh_CN.lm");
    auto ime = std::make_unique<PinyinIME>(std::move(dict), std::move(model));
    ime->setNBest(nbest);
    ime->setBeamSize(12);
    ime->setFrameSize(18);
    return new Session{std::move(ime), nullptr};
} catch (...) {
    return nullptr;
}

extern "C" void sentence_free(Session *session) noexcept { delete session; }

extern "C" void sentence_clear(Session *session) noexcept { session->context.reset(); }

// An unfinished initial can change the candidate lattice when extended.
// Decode it from scratch, and never use it as the next prefix.
static bool endsInFinal(std::string_view code) {
    if (code.ends_with("ng")) code.remove_suffix(2);
    else if (code.ends_with("n") || code.ends_with("r")) code.remove_suffix(1);
    return !code.empty() && std::string_view("aeiouv").find(code.back()) != std::string_view::npos;
}

extern "C" size_t sentence_read(Session *session, const char *keys, size_t len,
                                char *out, size_t capacity, float *margin) noexcept try {
    *margin = 0;
    auto &context = session->context;
    const std::string_view code(keys, len);
    if (!context || !code.starts_with(context->userInput()) ||
        !endsInFinal(context->userInput()) || !endsInFinal(code)) {
        context = std::make_unique<PinyinContext>(session->ime.get());
    }
    auto &input = *context;
    const auto suffix = code.substr(input.userInput().size());
    if (!suffix.empty() && !input.type(suffix)) {
        context.reset();
        return 0;
    }
    size_t used = 0;
    const auto &all = input.candidates();
    for (const auto &item : all) {
        if (item.sentence().empty() || item.sentence().back()->to()->index() != len) break;
        if (all.size() > 1 && &item == &all[1]) *margin = all[0].score() - item.score();
        auto text = item.toString();
        auto syllables = input.candidateFullPinyin(item);
        if (text.size() + syllables.size() + 2 > capacity - used) break;
        std::memcpy(out + used, text.c_str(), text.size() + 1);
        used += text.size() + 1;
        std::memcpy(out + used, syllables.c_str(), syllables.size() + 1);
        used += syllables.size() + 1;
    }
    return used;
} catch (...) {
    session->context.reset();
    return 0;
}

extern "C" size_t sentence_initials(Session *session, const char *keys, size_t len,
                                   char *out, size_t capacity) noexcept try {
    if (len < 3 || len > 6) return 0;
    char code[12]{}; // A zero final matches any final for this initial.
    size_t ambiguous[3], count = 0;
    for (size_t i = 0; i < len; ++i) {
        const auto initial = PinyinEncoder::stringToInitial(std::string(1, keys[i]));
        if (initial == PinyinInitial::Invalid || initial == PinyinInitial::Zero) return 0;
        code[i * 2] = static_cast<char>(initial);
        if (keys[i] == 'c' || keys[i] == 's' || keys[i] == 'z') {
            if (count == 3) return 0;
            ambiguous[count++] = i;
        }
    }
    auto &ime = *session->ime;
    std::string best;
    float peak = 0;
    for (unsigned mask = 0; mask < (1u << count); ++mask) {
        for (size_t j = 0; j < count; ++j) {
            auto i = ambiguous[j];
            std::string py(1, keys[i]);
            if (mask & (1u << j)) py += 'h';
            code[2 * i] = static_cast<char>(PinyinEncoder::stringToInitial(py));
        }
        ime.dict()->matchWords(code, 2 * len, [&](auto, std::string_view word, float cost) {
            if (word.size() != 3 * len) return true;
            const auto score = ime.model()->singleWordScore(word) + cost;
            if (best.empty() || score > peak || (score == peak && word < best)) {
                peak = score;
                best.assign(word);
            }
            return true;
        });
    }
    if (best.empty() || best.size() > capacity) return 0;
    std::memcpy(out, best.data(), best.size());
    return best.size();
} catch (...) {
    return 0;
}
