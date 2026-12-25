// Ponte para a Signalsmith Stretch (MIT): muda o tom e a duração de uma faixa inteira.
#include "signalsmith-stretch/signalsmith-stretch.h"
#include <cstdint>

using Estica = signalsmith::stretch::SignalsmithStretch<float>;

static void prepara(Estica &s, int canais, float semitons) {
	s.presetDefault(canais, 48000.0f);
	s.setTransposeSemitones(semitons, 8000.0f/48000.0f);
}

/// A faixa como está no disco (16 bits, canais entrelaçados). Depois do fim é silêncio.
struct Fonte {
	const int16_t *d;
	int canais, quadros, pula;
	struct Canal {
		const Fonte &f;
		int c;
		float operator[](int i) const {
			i += f.pula;
			return i < f.quadros ? f.d[size_t(i)*f.canais + c]/32768.0f : 0.0f;
		}
	};
	Canal operator[](int c) const { return {*this, c}; }
};

/// Recebe uma amostra: 1 = continue, 0 = deu erro ao gravar.
typedef int (*Recebe)(void *quem, const float *d, int n);

/// O que sai da conta, em ordem. Faz o mesmo acerto de atraso do `exact` da biblioteca, sem guardar a faixa:
/// o começo volta dobrado sobre si mesmo e tudo anda `atraso` quadros para trás.
struct Saida {
	int canais, atraso, dobra;
	Recebe recebe;
	void *quem;
	std::vector<float> cab, b;
	Saida(int canais, int atraso, int quadros, Recebe recebe, void *quem) : canais(canais), atraso(atraso), dobra(std::min(quadros - atraso, atraso)), recebe(recebe), quem(quem), cab(size_t(atraso)*canais) {
		b.reserve(8192*canais);
	}
	struct Lugar {
		Saida &s;
		int c, i;
		void operator=(float v) {
			if (i < s.atraso) {
				s.cab[size_t(i)*s.canais + c] = v;
				return;
			}
			int q = i - s.atraso;
			if (q < s.dobra) v -= s.cab[size_t(s.atraso - 1 - q)*s.canais + c];
			s.poe(v);
		}
	};
	struct Canal {
		Saida &s;
		int c;
		Lugar operator[](int i) const { return {s, c, i}; }
	};
	Canal operator[](int c) { return {*this, c}; }
	void poe(float v) {
		b.push_back(v);
		if (b.size() == size_t(8192)*canais) solta();
	}
	void solta() {
		if (!recebe(quem, b.data(), int(b.size()))) throw 0;
		b.clear();
	}
};

/// Lê do arquivo e entrega aos poucos. O som é o mesmo de `tom_muda`, bit a bit.
extern "C" int tom_corre(const int16_t *entra, int canais, int quadros, int quadros_sai, float semitons, Recebe recebe, void *quem) {
	try {
		Estica s(1); // semente fixa: o mesmo pedido dá sempre o mesmo som
		prepara(s, canais, semitons);
		int atraso = s.outputLatency();
		if (quadros_sai < atraso*2) return 0;
		Fonte f{entra, canais, quadros, 0};
		s.seek(f, s.inputLatency(), float(quadros)/quadros_sai);
		f.pula = s.inputLatency();
		Saida o(canais, atraso, quadros_sai, recebe, quem);
		s.process(f, quadros, o, quadros_sai);
		std::vector<std::vector<float>> fim(canais, std::vector<float>(atraso));
		s.flush(fim, atraso);
		for (int i = 0; i < atraso; ++i) {
			for (auto &c : fim) o.poe(c[i]);
		}
		o.solta();
		return 1;
	} catch (...) {
		return 0;
	}
}

/// Tudo na memória: a referência dos testes.
extern "C" int tom_muda(const float *const *entra, float *const *sai, int canais, int quadros, int quadros_sai, float semitons) {
	try {
		Estica s(1);
		prepara(s, canais, semitons);
		return s.exact(entra, quadros, sai, quadros_sai) ? 1 : 0;
	} catch (...) {
		return 0;
	}
}
