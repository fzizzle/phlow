"""Stands in for systemd-logind on the bus of a QA run (see qa/desk.sh).

Answers Inhibit with one end of a pipe, as logind does, and says in a line when
a lock is taken and when its holder has let go of it.
"""

import os
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

MANAGER = """<node><interface name='org.freedesktop.login1.Manager'>
<method name='Inhibit'><arg type='s' direction='in'/><arg type='s' direction='in'/>
<arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='h' direction='out'/></method>
</interface></node>"""


def say(words):
    print(f"{time.monotonic():.1f} {words}", flush=True)


def call(_bus, _sender, _path, _interface, _method, args, invocation):
    what, who, why, mode = args.unpack()
    mine, theirs = os.pipe()
    say(f"held: {what} by {who}, {mode}: {why}")

    def ended(_fd, _condition):
        say("let go")
        os.close(mine)
        return False

    GLib.io_add_watch(mine, GLib.PRIORITY_DEFAULT, GLib.IOCondition.HUP, ended)
    ends = Gio.UnixFDList.new_from_array([theirs])
    invocation.return_value_with_unix_fd_list(GLib.Variant("(h)", (0,)), ends)


def own(bus, _name):
    interface = Gio.DBusNodeInfo.new_for_xml(MANAGER).interfaces[0]
    bus.register_object("/org/freedesktop/login1", interface, call, None, None)


Gio.bus_own_name(Gio.BusType.SESSION, "org.freedesktop.login1", Gio.BusNameOwnerFlags.NONE, own, None, None)
say("ready")
GLib.MainLoop().run()
