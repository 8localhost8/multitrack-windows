// Roda o atualizar.sh que vai embutido. É um programa, e não um script, porque o gerenciador
// de arquivos do Xubuntu abre script como texto e programa ele executa com dois cliques.
#include <stdio.h>
#include <unistd.h>
#include "atualizar.h"

int main(void) {
    char eu[4096];
    ssize_t n = readlink("/proc/self/exe", eu, sizeof eu - 1);
    eu[n < 0 ? 0 : n] = 0;
    execlp("bash", "bash", "-c", atualizar, eu, (char *)NULL);
    perror("bash");
    return 1;
}
