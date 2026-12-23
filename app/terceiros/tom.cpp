// Ponte para a Signalsmith Stretch (MIT): muda o tom e a duração de uma faixa inteira.
#include "signalsmith-stretch/signalsmith-stretch.h"

extern "C" int tom_muda(const float *const *entra, float *const *sai, int canais, int quadros, int quadros_sai, float semitons) {
	try {
		signalsmith::stretch::SignalsmithStretch<float> s(1); // semente fixa: o mesmo pedido dá sempre o mesmo som
		s.presetDefault(canais, 48000.0f);
		s.setTransposeSemitones(semitons, 8000.0f/48000.0f);
		return s.exact(entra, quadros, sai, quadros_sai) ? 1 : 0;
	} catch (...) {
		return 0;
	}
}
