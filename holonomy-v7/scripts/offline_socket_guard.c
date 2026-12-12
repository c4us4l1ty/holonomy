/* Test-only Linux seccomp launcher; this is not the product sandbox. */
#define _GNU_SOURCE
#include <errno.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>

#define RET_ALLOW BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW)

static int install_filter(void) {
    struct sock_filter instructions[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, __NR_socket, 0, 4),
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS,
                 offsetof(struct seccomp_data, args[0])),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, AF_INET, 1, 0),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, AF_INET6, 0, 1),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | (EPERM & SECCOMP_RET_DATA)),
        RET_ALLOW,
    };
    struct sock_fprog program = {
        .len = (unsigned short)(sizeof(instructions) / sizeof(instructions[0])),
        .filter = instructions,
    };

    if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0) {
        perror("prctl(PR_SET_NO_NEW_PRIVS)");
        return -1;
    }
    if (prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program) != 0) {
        perror("prctl(PR_SET_SECCOMP)");
        return -1;
    }
    return 0;
}

static int verify_blocked_domain(int domain) {
    errno = 0;
    int fd = socket(domain, SOCK_STREAM, 0);
    if (fd >= 0) {
        close(fd);
        fprintf(stderr, "seccomp allowed forbidden socket domain %d\n", domain);
        return -1;
    }
    if (errno != EPERM) {
        fprintf(stderr, "socket domain %d failed with unexpected errno %d\n", domain, errno);
        return -1;
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: offline_socket_guard APP [ARGS...]\n");
        return 2;
    }
    if (install_filter() != 0 || verify_blocked_domain(AF_INET) != 0 ||
        verify_blocked_domain(AF_INET6) != 0) {
        return 1;
    }

    int local_fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (local_fd < 0) {
        perror("AF_UNIX socket unexpectedly blocked");
        return 1;
    }
    close(local_fd);
    puts("HOLONOMY_NETWORK_GUARD_ACTIVE");
    puts("HOLONOMY_INET_SOCKET_DENIAL_VERIFIED");
    fflush(stdout);

    execvp(argv[1], &argv[1]);
    perror("execvp");
    return errno == ENOENT ? 127 : 126;
}
