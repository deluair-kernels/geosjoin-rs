#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <pthread.h>
#include <stdatomic.h>

typedef struct { double x, y; } Point;
typedef struct { Point a, b; } Edge;
typedef struct { uint32_t n; Edge *edges; } Band;
typedef struct { double xmin, ymin, xmax, ymax; uint32_t n; Band *bands; } Polygon;

static uint32_t band_id(const Polygon *p, double y) {
    double i = (y - p->ymin) * (p->n / (p->ymax - p->ymin));
    return i >= p->n ? p->n - 1 : (uint32_t)i;
}
typedef struct { uint32_t n; uint32_t *ids; } Bucket;

static uint64_t now(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) abort();
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

static int contains(const Polygon *poly, Point p) {
    int inside = 0;
    Band band = poly->bands[band_id(poly, p.y)];
    for (uint32_t k = 0; k < band.n; ++k) {
        Point a = band.edges[k].a, b = band.edges[k].b;
        if (p.y < fmin(a.y,b.y) || p.y > fmax(a.y,b.y) || p.x > fmax(a.x,b.x)) continue;
        int crosses = (a.y > p.y) != (b.y > p.y);
        if (p.x < fmin(a.x,b.x)) {
            inside ^= crosses;
            continue;
        }
        double det = (b.x-a.x)*(p.y-a.y) - (b.y-a.y)*(p.x-a.x);
        if (det == 0) return 0;
        inside ^= crosses && ((det > 0) == (b.y > a.y));
    }
    return inside;
}

static void read_data(void *dst, size_t size, size_t count) {
    if (fread(dst, size, count, stdin) != count) abort();
}

typedef struct {
    pthread_t thread;
    size_t count, capacity;
    uint64_t *pairs;
} Worker;

static Point *points;
static Polygon *polys;
static Bucket buckets[180][360];
static uint32_t npoints;
static atomic_uint next;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t start = PTHREAD_COND_INITIALIZER, done = PTHREAD_COND_INITIALIZER;
static int generation, completed;

static int lat(double v) { return (int)fmin(179, v+90); }
static int lon(double v) { return (int)fmin(359, v+180); }

static void join(Worker *w) {
    size_t count = 0;
    for (;;) {
        uint32_t first = atomic_fetch_add(&next, 1024);
        if (first >= npoints) break;
        for (uint32_t i = first; i < first+1024 && i < npoints; ++i) {
            Point q = points[i];
            Bucket b = buckets[lat(q.y)][lon(q.x)];
            for (uint32_t t = 0; t < b.n; ++t) {
                uint32_t j = b.ids[t];
                Polygon *p = &polys[j];
                if (q.x < p->xmin || q.x > p->xmax || q.y < p->ymin || q.y > p->ymax) continue;
                if (!contains(p, q)) continue;
                if (count == w->capacity) {
                    w->capacity *= 2;
                    w->pairs = realloc(w->pairs, w->capacity * sizeof(uint64_t));
                    if (!w->pairs) abort();
                }
                w->pairs[count++] = ((uint64_t)i << 32) | j;
            }
        }
    }
    w->count = count;
}

static void *worker(void *arg) {
    pthread_mutex_lock(&lock);
    for (int run = 0; run < 10; ++run) {
        while (generation == run) pthread_cond_wait(&start, &lock);
        pthread_mutex_unlock(&lock);
        join(arg);
        pthread_mutex_lock(&lock);
        ++completed;
        pthread_cond_signal(&done);
    }
    pthread_mutex_unlock(&lock);
    return NULL;
}

int main(int argc, char **argv) {
    if (argc != 2) abort();
    int threads = atoi(argv[1]);
    if (threads < 1) abort();
    uint32_t n;
    read_data(&n, sizeof(n), 1);
    polys = calloc(n, sizeof(*polys));
    for (uint32_t j = 0; j < n; ++j) {
        Polygon *p = &polys[j];
        read_data(&p->xmin, sizeof(double), 4);
        uint32_t count;
        read_data(&count, sizeof(count), 1);
        p->n = (uint32_t)ceil(sqrt(count));
        p->bands = calloc(p->n, sizeof(Band));
        for (uint32_t k = 0; k < count; ++k) {
            Edge e;
            read_data(&e, sizeof(e), 1);
            uint32_t lo = band_id(p, fmin(e.a.y, e.b.y));
            uint32_t hi = band_id(p, fmax(e.a.y, e.b.y));
            for (uint32_t b = lo; b <= hi; ++b) {
                Band *band = &p->bands[b];
                band->edges = realloc(band->edges, (band->n + 1) * sizeof(Edge));
                if (!band->edges) abort();
                band->edges[band->n++] = e;
            }
        }
    }
    read_data(&npoints, sizeof(npoints), 1);
    points = calloc(npoints, sizeof(Point));
    read_data(points, sizeof(Point), npoints);
    for (uint32_t j = 0; j < n; ++j) {
        Polygon *p = &polys[j];
        for (int y = lat(p->ymin); y <= lat(p->ymax); ++y) {
            for (int x = lon(p->xmin); x <= lon(p->xmax); ++x) {
                Bucket *b = &buckets[y][x];
                b->ids = realloc(b->ids, (b->n+1)*sizeof(uint32_t));
                if (!b->ids) abort();
                b->ids[b->n++] = j;
            }
        }
    }
    Worker *pool = calloc(threads, sizeof(Worker));
    for (int t = 0; t < threads; ++t) {
        pool[t].capacity = 2*npoints/threads+1;
        pool[t].pairs = malloc(pool[t].capacity * sizeof(uint64_t));
        if (!pool[t].pairs) abort();
        if (threads > 1 && pthread_create(&pool[t].thread, NULL, worker, &pool[t])) abort();
    }
    for (int run = 0; run < 10; ++run) {
        atomic_store(&next, 0);
        uint64_t begin = now();
        if (threads == 1) {
            join(pool);
        } else {
            pthread_mutex_lock(&lock);
            completed = 0;
            ++generation;
            pthread_cond_broadcast(&start);
            while (completed < threads) pthread_cond_wait(&done, &lock);
            pthread_mutex_unlock(&lock);
        }
        uint64_t elapsed = now()-begin, checksum = 0;
        size_t count = 0;
        FILE *f = run == 9 ? fopen("target/c.pairs", "wb") : NULL;
        if (run == 9 && !f) abort();
        for (int t = 0; t < threads; ++t) {
            Worker w = pool[t];
            count += w.count;
            for (size_t k = 0; k < w.count; ++k)
                checksum += ((w.pairs[k] >> 32)+1)*((uint32_t)w.pairs[k]+1);
            if (f && fwrite(w.pairs, sizeof(uint64_t), w.count, f) != w.count) abort();
        }
        if (f && fclose(f)) abort();
        printf("%" PRIu64 " %zu %" PRIu64 "\n", elapsed, count, checksum);
    }
    for (int t = 0; t < threads; ++t) {
        if (threads > 1) pthread_join(pool[t].thread, NULL);
        free(pool[t].pairs);
    }
    free(pool);
    for (uint32_t j = 0; j < n; ++j) {
        for (uint32_t k = 0; k < polys[j].n; ++k) free(polys[j].bands[k].edges);
        free(polys[j].bands);
    }
    for (int y = 0; y < 180; ++y)
        for (int x = 0; x < 360; ++x) free(buckets[y][x].ids);
    free(polys);
    free(points);
}
