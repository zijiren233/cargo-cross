#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The length of the greeting for name, in bytes */
size_t greeting_size(const char *name);

/* What a greeting refers to: the sizes come from the headers of the target */
typedef struct {
    long count;
    size_t length;
} greeting_ref;

#ifdef __cplusplus
}
#endif
