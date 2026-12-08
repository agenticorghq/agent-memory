#!/usr/bin/env python3
"""The few network-namespace plumbing calls `agent-memory-bench recall-e2e` needs, over rtnetlink,
standard library only, because the dev VMs have no `ip` (iproute2).

    netlink.py veth <host_if> <peer_if> <pid>   a veth pair; the peer end moves into pid's netns
    netlink.py addr <if> <a.b.c.d/len>          add an IPv4 address (in the current netns)
    netlink.py up <if>                          set the link up (in the current netns)
    netlink.py del <if>                         delete a link (its peer goes with it)

Needs CAP_NET_ADMIN in the namespace it runs in (root on the host, or the owner of the netns).
"""

import socket
import struct
import sys

NLM_F_REQUEST, NLM_F_ACK, NLM_F_EXCL, NLM_F_CREATE = 1, 4, 0x200, 0x400
RTM_NEWLINK, RTM_DELLINK, RTM_NEWADDR = 16, 17, 20
IFLA_IFNAME, IFLA_LINKINFO, IFLA_NET_NS_PID = 3, 18, 19
IFLA_INFO_KIND, IFLA_INFO_DATA, VETH_INFO_PEER = 1, 2, 1
IFA_ADDRESS, IFA_LOCAL = 1, 2
IFF_UP = 1


def attr(kind, payload):
    n = 4 + len(payload)
    return struct.pack("HH", n, kind) + payload + b"\0" * ((4 - n % 4) % 4)


def cstr(s):
    return s.encode() + b"\0"


def request(msg_type, flags, body):
    sock = socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, socket.NETLINK_ROUTE)
    sock.bind((0, 0))
    msg = struct.pack("IHHII", 16 + len(body), msg_type, flags | NLM_F_REQUEST | NLM_F_ACK, 1, 0) + body
    sock.send(msg)
    data = sock.recv(65536)
    _length, kind, _flags, _seq, _pid = struct.unpack("IHHII", data[:16])
    if kind == 2:  # NLMSG_ERROR
        err = struct.unpack("i", data[16:20])[0]
        if err != 0:
            raise OSError(-err, "netlink: " + socket.errno.errorcode.get(-err, str(-err)))
    sock.close()


def ifinfo(index=0, flags=0, change=0):
    return struct.pack("BxHiII", 0, 0, index, flags, change)


def veth(host_if, peer_if, pid):
    peer = ifinfo() + attr(IFLA_IFNAME, cstr(peer_if)) + attr(IFLA_NET_NS_PID, struct.pack("I", pid))
    data = attr(IFLA_INFO_DATA, attr(VETH_INFO_PEER, peer))
    link = attr(IFLA_LINKINFO, attr(IFLA_INFO_KIND, b"veth") + data)
    request(RTM_NEWLINK, NLM_F_CREATE | NLM_F_EXCL, ifinfo() + attr(IFLA_IFNAME, cstr(host_if)) + link)


def index(name):
    return socket.if_nametoindex(name)


def addr(name, cidr):
    ip, plen = cidr.split("/")
    raw = socket.inet_aton(ip)
    body = struct.pack("BBBBI", socket.AF_INET, int(plen), 0, 0, index(name)) + attr(IFA_LOCAL, raw) + attr(IFA_ADDRESS, raw)
    request(RTM_NEWADDR, NLM_F_CREATE | NLM_F_EXCL, body)


def up(name):
    request(RTM_NEWLINK, 0, ifinfo(index(name), IFF_UP, IFF_UP))


def delete(name):
    request(RTM_DELLINK, 0, ifinfo(index(name)))


def main(argv):
    try:
        if argv[1] == "veth" and len(argv) == 5:
            veth(argv[2], argv[3], int(argv[4]))
        elif argv[1] == "addr" and len(argv) == 4:
            addr(argv[2], argv[3])
        elif argv[1] == "up" and len(argv) == 3:
            up(argv[2])
        elif argv[1] == "del" and len(argv) == 3:
            delete(argv[2])
        else:
            print(__doc__)
            return 2
    except OSError as e:
        print("netlink.py %s: %s" % (" ".join(argv[1:]), e), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
