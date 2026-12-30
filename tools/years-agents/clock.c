// LD_PRELOAD: shifts the wall clock of a program by $CLOCK_SHIFT seconds
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdlib.h>
#include <sys/time.h>
#include <time.h>
static long shift(void){static long s=0;static int k=0;if(!k){const char*e=getenv("CLOCK_SHIFT");s=e?atol(e):0;k=1;}return s;}
int clock_gettime(clockid_t c,struct timespec*t){static int(*f)(clockid_t,struct timespec*);if(!f)f=dlsym(RTLD_NEXT,"clock_gettime");int r=f(c,t);if(!r&&(c==CLOCK_REALTIME||c==CLOCK_REALTIME_COARSE))t->tv_sec+=shift();return r;}
int gettimeofday(struct timeval*restrict t,void*restrict z){static int(*f)(struct timeval*,void*);if(!f)f=dlsym(RTLD_NEXT,"gettimeofday");int r=f(t,z);if(!r&&t)t->tv_sec+=shift();return r;}
time_t time(time_t*p){struct timespec t;clock_gettime(CLOCK_REALTIME,&t);if(p)*p=t.tv_sec;return t.tv_sec;}
