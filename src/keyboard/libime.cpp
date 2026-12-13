#include <libime/core/userlanguagemodel.h>
#include <libime/pinyin/pinyincontext.h>
#include <libime/pinyin/pinyindictionary.h>
#include <libime/pinyin/pinyinime.h>
#include <cstring>

using namespace libime;

extern "C" PinyinIME *sentence_new() noexcept try {
    auto dict = std::make_unique<PinyinDictionary>();
    dict->load(0, "/usr/share/libime/sc.dict", PinyinDictFormat::Binary);
    auto model = std::make_unique<UserLanguageModel>("/usr/lib/x86_64-linux-gnu/libime/zh_CN.lm");
    auto ime = std::make_unique<PinyinIME>(std::move(dict), std::move(model));
    ime->setNBest(4);
    ime->setBeamSize(12);
    ime->setFrameSize(18);
    return ime.release();
} catch (...) {
    return nullptr;
}

extern "C" void sentence_free(PinyinIME *ime) noexcept { delete ime; }

extern "C" size_t sentence_read(PinyinIME *ime, const char *keys, size_t len,
                                char *out, size_t capacity) noexcept try {
    PinyinContext input(ime);
    if (!input.type(std::string_view(keys, len))) return 0;
    size_t used = 0;
    for (const auto &item : input.candidates()) {
        if (item.sentence().empty() || item.sentence().back()->to()->index() != len) break;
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
    return 0;
}
