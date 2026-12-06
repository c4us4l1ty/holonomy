#define _POSIX_C_SOURCE 200809L
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <wayland-client.h>
#include "input-method-unstable-v2-client-protocol.h"
#include "virtual-keyboard-unstable-v1-client-protocol.h"
#include <xkbcommon/xkbcommon.h>

struct ime_state {
    struct wl_display *display;
    struct wl_seat *seat;
    struct zwp_input_method_manager_v2 *manager;
    struct zwp_virtual_keyboard_manager_v1 *virtual_keyboard_manager;
    struct zwp_virtual_keyboard_v1 *virtual_keyboard;
    struct zwp_input_method_v2 *input_method;
    uint32_t serial;
    uint32_t keyboard_time;
    int have_serial;
};

static void virtual_key(struct ime_state *state, uint32_t key, uint32_t key_state) {
    zwp_virtual_keyboard_v1_key(state->virtual_keyboard, state->keyboard_time++, key, key_state);
}

static void input_method_activate(void *data, struct zwp_input_method_v2 *method) {
    (void)data;
    (void)method;
    puts("IME_ACTIVATED");
    fflush(stdout);
}

static void input_method_deactivate(void *data, struct zwp_input_method_v2 *method) {
    (void)data;
    (void)method;
    puts("IME_DEACTIVATED");
    fflush(stdout);
}

static void input_method_surrounding_text(void *data, struct zwp_input_method_v2 *method,
                                          const char *text, uint32_t cursor, uint32_t anchor) {
    (void)data;
    (void)method;
    (void)text;
    (void)cursor;
    (void)anchor;
}

static void input_method_text_change_cause(void *data, struct zwp_input_method_v2 *method,
                                           uint32_t cause) {
    (void)data;
    (void)method;
    (void)cause;
}

static void input_method_content_type(void *data, struct zwp_input_method_v2 *method,
                                      uint32_t hint, uint32_t purpose) {
    (void)data;
    (void)method;
    (void)hint;
    (void)purpose;
}

static void input_method_done(void *data, struct zwp_input_method_v2 *method) {
    (void)method;
    struct ime_state *state = data;
    state->serial += 1;
    state->have_serial = 1;
    printf("IME_READY=%u\n", state->serial);
    fflush(stdout);
}

static void input_method_unavailable(void *data, struct zwp_input_method_v2 *method) {
    (void)data;
    (void)method;
    fputs("text-input-v3 input method became unavailable\n", stderr);
}

static const struct zwp_input_method_v2_listener input_method_listener = {
    .activate = input_method_activate,
    .deactivate = input_method_deactivate,
    .surrounding_text = input_method_surrounding_text,
    .text_change_cause = input_method_text_change_cause,
    .content_type = input_method_content_type,
    .done = input_method_done,
    .unavailable = input_method_unavailable,
};

static void registry_global(void *data, struct wl_registry *registry, uint32_t name,
                            const char *interface, uint32_t version) {
    struct ime_state *state = data;
    if (getenv("HOLONOMY_WAYLAND_DIAGNOSTICS")) {
        fprintf(stderr, "WAYLAND_GLOBAL %s version=%u\n", interface, version);
    }
    if (strcmp(interface, wl_seat_interface.name) == 0 && !state->seat) {
        state->seat = wl_registry_bind(registry, name, &wl_seat_interface,
                                       version < 7 ? version : 7);
    } else if (strcmp(interface, zwp_input_method_manager_v2_interface.name) == 0 &&
               !state->manager) {
        state->manager = wl_registry_bind(registry, name,
                                          &zwp_input_method_manager_v2_interface, 1);
    } else if (strcmp(interface, zwp_virtual_keyboard_manager_v1_interface.name) == 0 &&
               !state->virtual_keyboard_manager) {
        state->virtual_keyboard_manager =
            wl_registry_bind(registry, name, &zwp_virtual_keyboard_manager_v1_interface, 1);
    }
}

static void registry_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener registry_listener = {
    .global = registry_global,
    .global_remove = registry_remove,
};

static int set_virtual_keyboard_keymap(struct ime_state *state) {
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (!context) {
        fputs("failed to create xkb context for virtual keyboard\n", stderr);
        return -1;
    }
    struct xkb_rule_names names = {0};
    struct xkb_keymap *keymap =
        xkb_keymap_new_from_names(context, &names, XKB_KEYMAP_COMPILE_NO_FLAGS);
    if (!keymap) {
        xkb_context_unref(context);
        fputs("failed to compile virtual keyboard keymap\n", stderr);
        return -1;
    }
    char *keymap_text = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
    if (!keymap_text) {
        xkb_keymap_unref(keymap);
        xkb_context_unref(context);
        fputs("failed to serialize virtual keyboard keymap\n", stderr);
        return -1;
    }

    char path[] = "/tmp/holonomy-wayland-keymap-XXXXXX";
    int fd = mkstemp(path);
    if (fd < 0) {
        perror("mkstemp for virtual keyboard keymap");
        free(keymap_text);
        xkb_keymap_unref(keymap);
        xkb_context_unref(context);
        return -1;
    }
    unlink(path);
    size_t keymap_size = strlen(keymap_text) + 1;
    ssize_t written = write(fd, keymap_text, keymap_size);
    if (written != (ssize_t)keymap_size || lseek(fd, 0, SEEK_SET) < 0) {
        perror("write virtual keyboard keymap");
        close(fd);
        free(keymap_text);
        xkb_keymap_unref(keymap);
        xkb_context_unref(context);
        return -1;
    }

    zwp_virtual_keyboard_v1_keymap(state->virtual_keyboard, 1, fd, (uint32_t)keymap_size);
    int result = wl_display_flush(state->display);
    close(fd);
    free(keymap_text);
    xkb_keymap_unref(keymap);
    xkb_context_unref(context);
    return result < 0 ? -1 : 0;
}

static int send_command(struct ime_state *state, const char *command) {
    if (strcmp(command, "focus") == 0) {
        virtual_key(state, 42, 1);
        virtual_key(state, 42, 0);
        return wl_display_flush(state->display) < 0 ? -1 : 0;
    }
    if (strcmp(command, "left") == 0) {
        virtual_key(state, 105, 1);
        virtual_key(state, 105, 0);
        return wl_display_flush(state->display) < 0 ? -1 : 0;
    }
    if (strcmp(command, "shift-left") == 0) {
        virtual_key(state, 42, 1);
        virtual_key(state, 105, 1);
        virtual_key(state, 105, 0);
        virtual_key(state, 42, 0);
        return wl_display_flush(state->display) < 0 ? -1 : 0;
    }
    if (strcmp(command, "backspace") == 0) {
        virtual_key(state, 14, 1);
        virtual_key(state, 14, 0);
        return wl_display_flush(state->display) < 0 ? -1 : 0;
    }
    if (!state->input_method || !state->have_serial) {
        fputs("input method has no current text-input-v3 serial\n", stderr);
        return -1;
    }

    if (strcmp(command, "preedit") == 0) {
        zwp_input_method_v2_set_preedit_string(state->input_method, "Ω", 0, 2);
    } else if (strcmp(command, "cancel") == 0) {
        zwp_input_method_v2_set_preedit_string(state->input_method, "", 0, 0);
    } else if (strcmp(command, "commit") == 0) {
        zwp_input_method_v2_set_preedit_string(state->input_method, "", 0, 0);
        zwp_input_method_v2_commit_string(state->input_method, "é");
    } else {
        fprintf(stderr, "unknown input method command: %s\n", command);
        return -1;
    }
    zwp_input_method_v2_commit(state->input_method, state->serial);
    return wl_display_flush(state->display) < 0 ? -1 : 0;
}

int main(void) {
    struct ime_state state = {0};
    state.display = wl_display_connect(NULL);
    if (!state.display) {
        perror("wl_display_connect");
        return 1;
    }
    struct wl_registry *registry = wl_display_get_registry(state.display);
    wl_registry_add_listener(registry, &registry_listener, &state);
    for (int attempt = 0; attempt < 150; attempt++) {
        if (wl_display_roundtrip(state.display) < 0) {
            break;
        }
        if (state.seat && state.manager && state.virtual_keyboard_manager) {
            break;
        }
        usleep(100000);
    }
    if (!state.seat || !state.manager || !state.virtual_keyboard_manager) {
        fprintf(stderr,
                "compositor globals: wl_seat=%s input-method-v2=%s virtual-keyboard-v1=%s\n",
                state.seat ? "present" : "missing",
                state.manager ? "present" : "missing",
                state.virtual_keyboard_manager ? "present" : "missing");
        return 2;
    }
    state.virtual_keyboard = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(
        state.virtual_keyboard_manager, state.seat);
    if (set_virtual_keyboard_keymap(&state) < 0 || wl_display_roundtrip(state.display) < 0) {
        fputs("failed to initialize the virtual keyboard keymap\n", stderr);
        return 3;
    }
    puts("VK_READY");
    fflush(stdout);
    state.input_method = zwp_input_method_manager_v2_get_input_method(state.manager, state.seat);
    zwp_input_method_v2_add_listener(state.input_method, &input_method_listener, &state);
    if (wl_display_roundtrip(state.display) < 0) {
        fputs("failed to initialize the Wayland input method\n", stderr);
        return 3;
    }

    char *line = NULL;
    size_t line_capacity = 0;
    struct pollfd fds[2] = {
        {.fd = wl_display_get_fd(state.display), .events = POLLIN},
        {.fd = STDIN_FILENO, .events = POLLIN},
    };
    for (;;) {
        if (wl_display_dispatch_pending(state.display) < 0 || wl_display_flush(state.display) < 0) {
            break;
        }
        int result = poll(fds, 2, -1);
        if (result < 0) {
            continue;
        }
        if (fds[0].revents & (POLLIN | POLLERR | POLLHUP)) {
            if (wl_display_dispatch(state.display) < 0) {
                break;
            }
        }
        if (fds[1].revents & (POLLIN | POLLHUP)) {
            ssize_t length = getline(&line, &line_capacity, stdin);
            if (length <= 0) {
                break;
            }
            line[strcspn(line, "\r\n")] = '\0';
            if (send_command(&state, line) < 0) {
                free(line);
                return 4;
            }
            printf("IME_SENT=%s\n", line);
            fflush(stdout);
        }
    }
    free(line);
    zwp_input_method_v2_destroy(state.input_method);
    zwp_virtual_keyboard_v1_destroy(state.virtual_keyboard);
    zwp_virtual_keyboard_manager_v1_destroy(state.virtual_keyboard_manager);
    zwp_input_method_manager_v2_destroy(state.manager);
    wl_seat_destroy(state.seat);
    wl_registry_destroy(registry);
    wl_display_disconnect(state.display);
    return 0;
}
