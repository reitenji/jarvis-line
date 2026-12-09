/* Build on the target; run from its staged runtime root. No Python or audio output. */
#include <stdio.h>
#include <string.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
static HMODULE load(const wchar_t *name) {
    wchar_t path[32768];
    DWORD n = GetFullPathNameW(name, 32768, path, NULL);
    return n && n < 32768 ? LoadLibraryExW(path, NULL,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) : NULL;
}
#define SYM GetProcAddress
#else
#include <dlfcn.h>
#define SYM dlsym
#endif

typedef struct {
    const void *(*get_api)(unsigned int);
    const char *(*version)(void);
} ApiBase;

int main(void) {
#ifdef _WIN32
    HMODULE ort = load(L"lib\\onnxruntime.dll"), es = load(L"lib\\libespeak-ng.dll");
#else
    void *ort = dlopen("./lib/libonnxruntime.so", RTLD_NOW | RTLD_LOCAL);
    void *es = dlopen("./lib/libespeak-ng.so", RTLD_NOW | RTLD_LOCAL);
#endif
    if (!ort || !es) return 1;
    const ApiBase *(*get_base)(void) = (const ApiBase *(*)(void))SYM(ort, "OrtGetApiBase");
    int (*init)(int,int,const char*,int) = (int (*)(int,int,const char*,int))SYM(es, "espeak_Initialize");
    int (*voice)(const char*) = (int (*)(const char*))SYM(es, "espeak_SetVoiceByName");
    const char *(*phonemes)(const void**,int,int) = (const char *(*)(const void**,int,int))SYM(es, "espeak_TextToPhonemes");
    if (!get_base || !init || !voice || !phonemes) return 2;
    const ApiBase *base = get_base();
    if (!base || !base->get_api(23) || strcmp(base->version(), "1.23.2")) return 3;
    if (init(2, 0, "share/espeak-ng-data", 0x8000) <= 0 || voice("en")) return 4;
    const void *text = "Ready.";
    const char *ipa = phonemes(&text, 1, 2);
    if (!ipa || !*ipa) return 5;
    puts("ORT API 23 and bundled English phonemization passed");
    return 0;
}
