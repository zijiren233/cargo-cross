#include <string>

extern "C" unsigned greeting_length(const char *name)
{
    std::string greeting(name);
    return static_cast<unsigned>(greeting.size() + 7);
}
