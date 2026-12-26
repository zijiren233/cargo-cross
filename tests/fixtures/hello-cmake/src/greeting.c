#include <string.h>
#include "table.h"

unsigned greeting_length(const char *name)
{
    return (unsigned)strlen(name) + 7 + table_length(name);
}
