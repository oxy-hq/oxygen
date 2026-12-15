#!/usr/bin/env python3
"""Independent encoder of `schema_hash`'s documented encoding (world.rs), for the
fba_inventory fixture (line 1) and the stockouts fixture (line 2: an occurrence target,
`given`, `first_seen: true`, no timezone). Fields are hard-coded from the fixtures; no
PyYAML, no Rust output.
Run: python3 -I schema_hash.py
"""
import struct

M = (1 << 64) - 1


def fnv1a64(b):
    h = 0xCBF29CE484222325
    for x in b:
        h ^= x
        h = (h * 0x100000001B3) & M
    return h


def mix64(z):
    z ^= z >> 30
    z = (z * 0xBF58476D1CE4E5B9) & M
    z ^= z >> 27
    z = (z * 0x94D049BB133111EB) & M
    return z ^ (z >> 31)


def h64(b):
    return mix64(fnv1a64(b))


def h128(b):
    return struct.pack("<Q", h64(b)) + struct.pack("<Q", h64(b"\xff" + b))


def s(v):
    e = v.encode("utf-8")
    return struct.pack("<I", len(e)) + e


def f(v):
    return struct.pack("<d", 0.0 if v == 0.0 else v)


def lst(items):
    return struct.pack("<I", len(items)) + b"".join(items)


def opt(v):
    return b"\x00" if v is None else b"\x01" + s(v)


def strs(xs):
    return lst([s(x) for x in xs])


INF = float("inf")

stages = [
    dict(
        name="daily",
        entity="products.sku", time="inventory.date", step="day", tz="America/Los_Angeles",
        context=["products.category", "products.launch_date"],
        state=["inventory.on_hand_end", "inventory.inbound_units"],
        action=["fbm_policy_shadow.order_qty", "listing.price"],
        reward=["orders.margin"],
        derived=["revenue"],
        auxiliary=[],
    )
]
targets = [
    dict(name="units_demand", stage="daily", actual="orders.units_sold", lo=0.0, hi=INF,
         kind="quantity", given=None, first_seen=0),
    dict(name="demand_cum_14d", stage="daily", actual="orders.units_sold_next_14d", lo=0.0, hi=INF,
         kind="quantity", given=None, first_seen=0),
]


def enc_stage(g):
    return (
        s(g["name"]) + s(g["entity"]) + s(g["time"]) + s(g["step"]) + opt(g["tz"])
        + strs(g["context"]) + strs(g["state"]) + strs(g["action"]) + strs(g["reward"])
        + strs(g["derived"]) + strs(g["auxiliary"])
    )


def enc_target(t):
    return (
        s(t["name"]) + s(t["stage"]) + s(t["actual"]) + f(t["lo"]) + f(t["hi"])
        + s(t["kind"]) + opt(t["given"]) + bytes([t["first_seen"]])
    )


def world_hash(stages, targets):
    body = lst([enc_stage(g) for g in stages]) + lst([enc_target(t) for t in targets])
    return h128(body).hex()


print(world_hash(stages, targets))

stockout_stages = [
    dict(
        name="hourly",
        entity="stores.id", time="sales.hour", step="hour", tz=None,
        context=[], state=["stock.on_hand"], action=[], reward=[], derived=[], auxiliary=[],
    )
]
stockout_targets = [
    dict(name="stockout", stage="hourly", actual="stock.out_flag", lo=0.0, hi=1.0,
         kind="occurrence", given=None, first_seen=0),
    dict(name="lost_units", stage="hourly", actual="sales.lost_units", lo=0.0, hi=INF,
         kind="quantity", given="stockout", first_seen=1),
]
print(world_hash(stockout_stages, stockout_targets))
