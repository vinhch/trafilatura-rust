// LD_PRELOAD heap meter: live and peak usable bytes plus allocation count, for any process on glibc.
#include <errno.h>
#include <malloc.h>
#include <stdatomic.h>
#include <stddef.h>

extern void *__libc_malloc(size_t), *__libc_calloc(size_t, size_t), *__libc_realloc(void *, size_t), *__libc_memalign(size_t, size_t);
extern void __libc_free(void *);
static atomic_long cur, peak, count, base, base_count;

static void *add(void *p) {
    if (!p) return p;
    long size = malloc_usable_size(p), now = atomic_fetch_add(&cur, size) + size, old = atomic_load(&peak);
    while (now > old && !atomic_compare_exchange_weak(&peak, &old, now)) {}
    atomic_fetch_add(&count, 1);
    return p;
}
static void sub(void *p) { if (p) atomic_fetch_sub(&cur, (long)malloc_usable_size(p)); }

void *malloc(size_t n) { return add(__libc_malloc(n)); }
void *calloc(size_t a, size_t b) { return add(__libc_calloc(a, b)); }
void *memalign(size_t a, size_t n) { return add(__libc_memalign(a, n)); }
void *aligned_alloc(size_t a, size_t n) { return add(__libc_memalign(a, n)); }
int posix_memalign(void **out, size_t a, size_t n) {
    void *p = __libc_memalign(a, n);
    if (!p) return ENOMEM;
    *out = add(p);
    return 0;
}
void free(void *p) { sub(p); __libc_free(p); }
void *realloc(void *p, size_t n) {
    long old = p ? (long)malloc_usable_size(p) : 0;
    void *q = __libc_realloc(p, n);
    if (q || n == 0) atomic_fetch_sub(&cur, old);
    return add(q);
}

void hs_reset(void) { long c = atomic_load(&cur); atomic_store(&base, c); atomic_store(&peak, c); atomic_store(&base_count, atomic_load(&count)); }
long hs_peak(void) { return atomic_load(&peak) - atomic_load(&base); }
long hs_count(void) { return atomic_load(&count) - atomic_load(&base_count); }
