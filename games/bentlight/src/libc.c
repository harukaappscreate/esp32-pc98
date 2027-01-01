/* What the compiler wants to find. Copyright (c) 2026 haruka_apps. MIT License. */
void *memset(void *d, int c, unsigned long n) {
    char *p = d;
    while (n--) *p++ = (char)c;
    return d;
}
void *memcpy(void *d, const void *s, unsigned long n) {
    char *p = d;
    const char *q = s;
    while (n--) *p++ = *q++;
    return d;
}
