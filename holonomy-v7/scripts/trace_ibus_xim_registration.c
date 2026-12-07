/*
 * Test-only LD_PRELOAD tracer for the IBus XIM startup smoke. IBus's current
 * X11 client does not report a failed IMOpenIM() result, so record the Xlib
 * selection/property operations that publish _XIM_SERVERS.
 */
#define _GNU_SOURCE

#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int (*real_x_set_selection_owner)(Display *, Atom, Window, Time);
static int (*real_x_change_property)(Display *, Window, Atom, Atom, int, int,
                                     const unsigned char *, int);
static Display *xim_servers_display;
static Atom xim_servers_atom = None;

static const char *map_state_name(int map_state) {
    switch (map_state) {
    case IsUnmapped:
        return "unmapped";
    case IsUnviewable:
        return "unviewable";
    case IsViewable:
        return "viewable";
    default:
        return "unknown";
    }
}

int XSetSelectionOwner(Display *display, Atom selection, Window owner, Time time) {
    if (real_x_set_selection_owner == NULL) {
        real_x_set_selection_owner =
            (int (*)(Display *, Atom, Window, Time))dlsym(RTLD_NEXT,
                                                           "XSetSelectionOwner");
    }
    if (real_x_set_selection_owner == NULL) {
        return 0;
    }

    int status = real_x_set_selection_owner(display, selection, owner, time);
    Window actual_owner = XGetSelectionOwner(display, selection);
    XWindowAttributes attributes;
    int have_attributes = owner != None &&
                          XGetWindowAttributes(display, owner, &attributes);
    char *selection_name = selection != None ? XGetAtomName(display, selection)
                                             : NULL;
    dprintf(STDERR_FILENO,
            "[xim-trace] set-selection display=%s atom=%s(%lu) requested=0x%lx "
            "actual=0x%lx status=%d attrs=%d map-state=%s(%d)\n",
            DisplayString(display), selection_name != NULL ? selection_name : "?",
            (unsigned long)selection, (unsigned long)owner,
            (unsigned long)actual_owner, status, have_attributes,
            have_attributes ? map_state_name(attributes.map_state) : "n/a",
            have_attributes ? attributes.map_state : -1);
    if (selection_name != NULL) {
        XFree(selection_name);
    }
    return status;
}

int XChangeProperty(Display *display, Window window, Atom property, Atom type,
                    int format, int mode, const unsigned char *data,
                    int element_count) {
    if (real_x_change_property == NULL) {
        real_x_change_property =
            (int (*)(Display *, Window, Atom, Atom, int, int,
                     const unsigned char *, int))dlsym(RTLD_NEXT,
                                                       "XChangeProperty");
    }
    if (real_x_change_property == NULL) {
        return 0;
    }

    int status = real_x_change_property(display, window, property, type, format,
                                        mode, data, element_count);
    if (xim_servers_atom == None || xim_servers_display != display) {
        xim_servers_atom = XInternAtom(display, "XIM_SERVERS", True);
        xim_servers_display = display;
    }
    if (xim_servers_atom != None && property == xim_servers_atom) {
        Atom actual_type = None;
        int actual_format = 0;
        unsigned long item_count = 0;
        unsigned long bytes_after = 0;
        unsigned char *property_data = NULL;
        int query_status = XGetWindowProperty(
            display, window, property, 0L, 64L, False, AnyPropertyType,
            &actual_type, &actual_format, &item_count, &bytes_after,
            &property_data);
        char *type_name = actual_type != None ? XGetAtomName(display, actual_type)
                                              : NULL;
        char *first_server_name = NULL;
        if (query_status == Success && actual_format == 32 && item_count > 0 &&
            property_data != NULL) {
            Atom first_server = (Atom)((unsigned long *)property_data)[0];
            first_server_name = XGetAtomName(display, first_server);
        }
        dprintf(STDERR_FILENO,
                "[xim-trace] change-XIM_SERVERS display=%s window=0x%lx "
                "status=%d query-status=%d type=%s(%lu) format=%d items=%lu "
                "bytes-after=%lu first-server=%s\n",
                DisplayString(display), (unsigned long)window, status,
                query_status, type_name != NULL ? type_name : "None",
                (unsigned long)actual_type, actual_format, item_count,
                bytes_after, first_server_name != NULL ? first_server_name : "?");
        if (first_server_name != NULL) {
            XFree(first_server_name);
        }
        if (type_name != NULL) {
            XFree(type_name);
        }
        if (property_data != NULL) {
            XFree(property_data);
        }
    }
    return status;
}
