#include "../../test_declarations.h"
#include "../../../../src/games/fh2/livery.c"
__declspec(dllexport) int Fh2TestAzimuthLiveryCompatibility(void *image) {
    return apply_livery(image);
}
__declspec(dllexport) int Fh2TestAzimuthPlacementTextures(void *image) {
    return apply_placement(image);
}
