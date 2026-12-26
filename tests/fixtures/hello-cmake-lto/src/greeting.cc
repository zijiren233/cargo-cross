#include <cstring>

extern "C" unsigned greeting_length(const char *name)
{
    return (unsigned)std::strlen(name);
}
