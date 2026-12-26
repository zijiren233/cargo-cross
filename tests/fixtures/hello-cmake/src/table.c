#include "table.h"

unsigned table_length(const char *name)
{
    unsigned total = 0;
    for (const char *p = name; *p; p++) {
        total = (total * 31 + (unsigned char)*p) % 7;
    }
    return total;
}
