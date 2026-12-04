// LD_PRELOAD shim for the Lomiri session under proot. Three independent fixes:
//
// 1. Retry waits that a signal interrupted. Mir's Wayland platform treats EINTR from its event
//    wait as fatal ("Failed to wait for event: Interrupted system call") and takes the whole shell
//    down, and signals reach that thread far more often under proot than on a real system. The
//    remaining timeout is recomputed so a retry never waits longer than the caller asked.
//
// 2. Apply GRID_UNIT_PX to the shell. Lomiri's UI toolkit starts from GRID_UNIT_PX but then
//    overwrites it with 8 x the screen scale reported by qtmir, which comes from Mir's output
//    scale, and Mir's Wayland platform never applies one (it stays 1.00). So the shell stays at
//    8px grid units, tiny on a phone. Wrapping UCUnits::getScreenScaling restores the value
//    the distro's own session script would have set.
//
// 3. Print a backtrace to stderr when the process crashes, which proot gives no other way to see
//    (no core dumps, no debugger). Mir installs its own handlers in Lomiri, which then take over.

#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <execinfo.h>
#include <signal.h>
#include <stdio.h>
#include <unistd.h>
#include <stdlib.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <time.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}

// Milliseconds left until `deadline`, or -1 for "wait forever" when the caller had no timeout.
static int left_ms(int original, long deadline) {
    if (original < 0) return -1;
    long left = deadline - now_ms();
    return left > 0 ? (int)left : 0;
}

int poll(struct pollfd *fds, nfds_t nfds, int timeout) {
    static int (*real)(struct pollfd *, nfds_t, int);
    if (!real) real = dlsym(RTLD_NEXT, "poll");
    long deadline = timeout > 0 ? now_ms() + timeout : 0;
    int result;
    while ((result = real(fds, nfds, timeout)) < 0 && errno == EINTR) {
        if (timeout > 0) timeout = left_ms(timeout, deadline);
    }
    return result;
}

int ppoll(struct pollfd *fds, nfds_t nfds, const struct timespec *timeout, const sigset_t *mask) {
    static int (*real)(struct pollfd *, nfds_t, const struct timespec *, const sigset_t *);
    if (!real) real = dlsym(RTLD_NEXT, "ppoll");
    struct timespec remaining;
    long deadline = 0;
    if (timeout) {
        deadline = now_ms() + timeout->tv_sec * 1000L + timeout->tv_nsec / 1000000L;
    }
    int result;
    while ((result = real(fds, nfds, timeout, mask)) < 0 && errno == EINTR) {
        if (timeout) {
            long left = deadline - now_ms();
            if (left < 0) left = 0;
            remaining.tv_sec = left / 1000;
            remaining.tv_nsec = (left % 1000) * 1000000L;
            timeout = &remaining;
        }
    }
    return result;
}

int epoll_wait(int epfd, struct epoll_event *events, int maxevents, int timeout) {
    static int (*real)(int, struct epoll_event *, int, int);
    if (!real) real = dlsym(RTLD_NEXT, "epoll_wait");
    long deadline = timeout > 0 ? now_ms() + timeout : 0;
    int result;
    while ((result = real(epfd, events, maxevents, timeout)) < 0 && errno == EINTR) {
        if (timeout > 0) timeout = left_ms(timeout, deadline);
    }
    return result;
}

int epoll_pwait(int epfd, struct epoll_event *events, int maxevents, int timeout,
                const sigset_t *mask) {
    static int (*real)(int, struct epoll_event *, int, int, const sigset_t *);
    if (!real) real = dlsym(RTLD_NEXT, "epoll_pwait");
    long deadline = timeout > 0 ? now_ms() + timeout : 0;
    int result;
    while ((result = real(epfd, events, maxevents, timeout, mask)) < 0 && errno == EINTR) {
        if (timeout > 0) timeout = left_ms(timeout, deadline);
    }
    return result;
}

// Both hooks below end up in the toolkit's UCUnits::setGridUnit, looked up in the toolkit's own
// handle: the toolkit is loaded later, through a QML plugin, so it is not in the global scope that
// RTLD_NEXT searches.
//
// What setGridUnit takes depends on the toolkit build: Debian's (Trixie) takes a scale factor, the
// grid unit being 8 x that, while Ubuntu's (Resolute) takes the grid unit in pixels. So the result
// is read back with gridUnit() and the other form is tried if it did not come out right.
typedef void (*scaling_fn)(void *, void *);
typedef void (*grid_setter_fn)(void *, float);
typedef float (*grid_getter_fn)(void *);

static void *toolkit(void) { return dlopen("libLomiriToolkit.so.5", RTLD_NOLOAD | RTLD_LAZY); }

static void apply_grid_unit(void *units) {
    static grid_setter_fn setter;
    static grid_getter_fn getter;
    const char *env = getenv("GRID_UNIT_PX");
    float want = env ? (float)atof(env) : 0.0f;
    if (!units || want <= 0.0f) return;
    if (!setter) {
        void *lib = toolkit();
        if (lib) {
            setter = (grid_setter_fn)dlsym(lib, "_ZN7UCUnits11setGridUnitEf");
            getter = (grid_getter_fn)dlsym(lib, "_ZN7UCUnits8gridUnitEv");
        }
        if (!setter) return;
    }
    setter(units, want / 8.0f);
    if (getter) {
        float got = getter(units);
        if (got < want - 0.5f || got > want + 0.5f) setter(units, want);
    }
}

// Hook 1: UCUnits::getScreenScaling(QScreen*), which overwrites the grid unit with
// 8 x the screen scale. Only reachable where the toolkit calls it through the PLT, as the Debian
// build does; Ubuntu links with -Bsymbolic-functions, so there the call is bound inside the
// library and this wrapper never runs. Hook 2 covers that case.
void _ZN7UCUnits16getScreenScalingEP7QScreen(void *self, void *screen) {
    static scaling_fn real;
    if (!real) {
        void *lib = toolkit();
        if (lib) real = (scaling_fn)dlsym(lib, "_ZN7UCUnits16getScreenScalingEP7QScreen");
        if (real == (scaling_fn)&_ZN7UCUnits16getScreenScalingEP7QScreen) real = 0; /* never recurse */
    }
    if (real) real(self, screen);
    apply_grid_unit(self);
}

// Hook 2: QQmlContext::setContextProperty(const QString&, QObject*). The toolkit registers its
// UCUnits object as the context property "units" through this call, which always goes through
// the PLT because it is in Qt's library, so it works on every distro. By then the object is fully
// constructed, so setting the grid unit sticks.
struct qarraydata {  // Qt 5's QArrayData, which QString points to
    int ref;
    int size;
    unsigned alloc;
    long long offset;
};

static int is_units(const void *qstring) {
    const struct qarraydata *d = *(const struct qarraydata *const *)qstring;
    if (!d || d->size != 5) return 0;
    const unsigned short *c = (const unsigned short *)((const char *)d + d->offset);
    return c[0] == 'u' && c[1] == 'n' && c[2] == 'i' && c[3] == 't' && c[4] == 's';
}

void _ZN11QQmlContext18setContextPropertyERK7QStringP7QObject(void *context, const void *name, void *object) {
    static void (*real)(void *, const void *, void *);
    if (!real) real = (void (*)(void *, const void *, void *))dlsym(RTLD_NEXT, "_ZN11QQmlContext18setContextPropertyERK7QStringP7QObject");
    if (name && is_units(name)) apply_grid_unit(object);
    if (real) real(context, name, object);
}

static void report_crash(int sig) {
    void *frames[32];
    int count = backtrace(frames, 32);
    dprintf(2, "androlomiri-shim: pid %d crashed with signal %d\n", (int)getpid(), sig);
    backtrace_symbols_fd(frames, count, 2);
    signal(sig, SIG_DFL);
    raise(sig);
}

__attribute__((constructor)) static void install_crash_reporter(void) {
    int signals[] = {SIGSEGV, SIGBUS, SIGABRT, SIGFPE, SIGILL};
    for (unsigned i = 0; i < sizeof(signals) / sizeof(signals[0]); i++) signal(signals[i], report_crash);
}
