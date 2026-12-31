#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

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
        if ((a.y > p.y) != (b.y > p.y)) {
            double det = (b.x-a.x)*(p.y-a.y) - (b.y-a.y)*(p.x-a.x);
            if (det == 0) return 0;
            inside ^= (det > 0) == (b.y > a.y);
        } else if (p.y == a.y && p.y == b.y &&
                   p.x >= fmin(a.x,b.x) && p.x <= fmax(a.x,b.x)) return 0;
    }
    return inside;
}

static void read_data(void *dst, size_t size, size_t count) {
    if (fread(dst, size, count, stdin) != count) abort();
}

int main(void) {
    uint32_t n;
    read_data(&n, sizeof(n), 1);
    Polygon *polys = calloc(n, sizeof(*polys));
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
    enum { WIDTH = 1440, HEIGHT = 720, N = WIDTH * HEIGHT };
    Point *points = calloc(N, sizeof(Point));
    Bucket buckets[180] = {0};
    for (int i = 0; i < N; ++i)
        points[i] = (Point){(i % WIDTH)*0.25-179.875, (i / WIDTH)*0.25-89.875};
    for (int y = 0; y < 180; ++y) {
        Bucket *b = &buckets[y];
        b->ids = calloc(n, sizeof(uint32_t));
        for (uint32_t j = 0; j < n; ++j)
            if (polys[j].ymin <= y-89 && polys[j].ymax >= y-90)
                b->ids[b->n++] = j;
    }
    size_t capacity = N;
    uint64_t *pairs = malloc(capacity * sizeof(*pairs));
    for (int run = 0; run < 8; ++run) {
        size_t count = 0;
        uint64_t start = now();
        for (uint32_t i = 0; i < N; ++i) {
            Point q = points[i];
            Bucket b = buckets[(int)(q.y+90)];
            for (uint32_t t = 0; t < b.n; ++t) {
                uint32_t j = b.ids[t];
                Polygon *p = &polys[j];
                if (q.x < p->xmin || q.x > p->xmax || q.y < p->ymin || q.y > p->ymax) continue;
                if (!contains(p, q)) continue;
                if (count == capacity) {
                    capacity *= 2;
                    pairs = realloc(pairs, capacity * sizeof(*pairs));
                    if (!pairs) abort();
                }
                pairs[count++] = ((uint64_t)i << 32) | j;
            }
        }
        uint64_t elapsed = now()-start, checksum = 0;
        for (size_t k = 0; k < count; ++k)
            checksum += ((pairs[k] >> 32)+1)*((uint32_t)pairs[k]+1);
        printf("%" PRIu64 " %zu %" PRIu64 "\n", elapsed, count, checksum);
        if (run == 7) {
            FILE *f = fopen("target/c.pairs", "wb");
            if (!f || fwrite(pairs, sizeof(*pairs), count, f) != count || fclose(f)) abort();
        }
    }
    for (uint32_t j = 0; j < n; ++j) {
        for (uint32_t k = 0; k < polys[j].n; ++k) free(polys[j].bands[k].edges);
        free(polys[j].bands);
    }
    for (int y = 0; y < 180; ++y) free(buckets[y].ids);
    free(polys);
    free(points);
    free(pairs);
}
