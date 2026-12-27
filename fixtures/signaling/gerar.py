"""Gera os vetores de `vetores.txt` e `numero-de-seguranca.txt`.

É uma segunda implementação, escrita só com a biblioteca padrão e sem nenhum código do projeto:
Ed25519 pela RFC 8032, COSE_Sign1 pela RFC 9052 e CBOR determinístico pela RFC 8949. Se o código em
Rust e este arquivo concordam byte a byte, o formato está bem definido.

As chaves são sementes de teste (32 bytes repetidos) e não pertencem a ninguém.

    python fixtures/signaling/gerar.py
"""

import hashlib
import pathlib

# Ed25519 -----------------------------------------------------------------------------------------
P = 2**255 - 19
Q = 2**252 + 27742317777372353535851937790883648493


def inv(x):
    return pow(x, P - 2, P)


D = -121665 * inv(121666) % P
ROOT = pow(2, (P - 1) // 4, P)


def recover_x(y, sign):
    square = (y * y - 1) * inv(D * y * y + 1) % P
    x = pow(square, (P + 3) // 8, P)
    if (x * x - square) % P:
        x = x * ROOT % P
    return x if x & 1 == sign else P - x


GY = 4 * inv(5) % P
GX = recover_x(GY, 0)
G = (GX, GY, 1, GX * GY % P)


def add(p, q):
    a = (p[1] - p[0]) * (q[1] - q[0]) % P
    b = (p[1] + p[0]) * (q[1] + q[0]) % P
    c = 2 * p[3] * q[3] * D % P
    d = 2 * p[2] * q[2] % P
    e, f, g, h = b - a, d - c, d + c, b + a
    return e * f % P, g * h % P, f * g % P, e * h % P


def mul(s, p):
    q = (0, 1, 1, 0)
    while s:
        if s & 1:
            q = add(q, p)
        p = add(p, p)
        s >>= 1
    return q


def compress(p):
    z = inv(p[2])
    x, y = p[0] * z % P, p[1] * z % P
    return (y | (x & 1) << 255).to_bytes(32, "little")


def expand(seed):
    h = bytearray(hashlib.sha512(seed).digest())
    h[0] &= 248
    h[31] = h[31] & 127 | 64
    return int.from_bytes(h[:32], "little"), bytes(h[32:])


def public(seed):
    return compress(mul(expand(seed)[0], G))


def sign(seed, message):
    a, prefix = expand(seed)
    r = int.from_bytes(hashlib.sha512(prefix + message).digest(), "little") % Q
    big_r = compress(mul(r, G))
    k = int.from_bytes(hashlib.sha512(big_r + public(seed) + message).digest(), "little") % Q
    return big_r + ((r + k * a) % Q).to_bytes(32, "little")


assert (
    public(bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")).hex()
    == "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
), "vetor 1 da RFC 8032"


# CBOR --------------------------------------------------------------------------------------------
def head(major, n):
    if n < 24:
        return bytes([major << 5 | n])
    for code, size in (24, 1), (25, 2), (26, 4), (27, 8):
        if n < 1 << 8 * size:
            return bytes([major << 5 | code]) + n.to_bytes(size, "big")
    raise ValueError(n)


def cbor(v):
    if v is None:
        return b"\xf6"
    if isinstance(v, int):
        return head(0, v) if v >= 0 else head(1, -1 - v)
    if isinstance(v, bytes):
        return head(2, len(v)) + v
    if isinstance(v, str):
        return head(3, len(v.encode())) + v.encode()
    if isinstance(v, list):
        return head(4, len(v)) + b"".join(map(cbor, v))
    if isinstance(v, dict):
        pairs = sorted((cbor(k), cbor(x)) for k, x in v.items() if x is not None)
        return head(5, len(pairs)) + b"".join(k + x for k, x in pairs)
    raise TypeError(type(v))


# COSE_Sign1 --------------------------------------------------------------------------------------
ED25519 = -19


def seal(seed, domain, payload, *, alg=ED25519, unprotected=None, kid=None):
    if isinstance(payload, dict):
        payload = cbor(payload)
    protected = cbor({1: alg, 4: public(seed) if kid is None else kid})
    signed = cbor(["Signature1", protected, domain.encode(), payload])
    return cbor([protected, unprotected or {}, payload, sign(seed, signed)])


# Vetores -----------------------------------------------------------------------------------------
A, B = bytes([1]) * 32, bytes([2]) * 32
ID_A, ID_B = public(A), public(B)
SESSION = bytes(range(16))
NONCE_A, NONCE_B = bytes([0xA0]) * 32, bytes([0xB0]) * 32
INVITE = "kluser-kvm/convite/v1/quem-controla"
GRANT = "kluser-kvm/autorizacao/v1/quem-recebe"
REFUSAL = "kluser-kvm/recusa/v1/quem-recebe"
OFFER = "kluser-kvm/proposta/v1/quem-controla"
ANSWER = "kluser-kvm/resposta/v1/quem-recebe"
CANCEL = "kluser-kvm/desistencia/v1"


def digest(b):
    return hashlib.sha256(b).digest()


invite_body = {1: 1, 2: SESSION, 3: ID_B, 4: NONCE_A, 5: 3, 6: 1, 7: 1_800_000_000}
invite = seal(A, INVITE, invite_body)
grant = seal(B, GRANT, {1: SESSION, 2: ID_A, 3: digest(invite), 4: NONCE_B, 5: 1})
refusal = seal(B, REFUSAL, {1: SESSION, 2: ID_A, 3: digest(invite), 4: 1})
offer = seal(A, OFFER, {1: SESSION, 2: ID_B, 3: digest(grant), 4: 77, 5: 1, 6: "v=0 de A"})
answer = seal(B, ANSWER, {1: SESSION, 2: ID_A, 3: digest(offer), 4: 77, 5: 1, 6: "v=0 de B"})
cancel = seal(A, CANCEL, {1: SESSION, 2: ID_B})

swapped = cbor(invite_body)
first, second = b"\x01\x01", b"\x02" + cbor(SESSION)
assert swapped[1:].startswith(first + second)
swapped = swapped[:1] + second + first + swapped[1 + len(first + second) :]

rows = [
    ("convite", "ok", invite),
    ("autorizacao", "ok", grant),
    ("recusa", "ok", refusal),
    ("proposta", "ok", offer),
    ("resposta", "ok", answer),
    ("desistencia", "ok", cancel),
    # Convites com assinatura correta que ainda assim precisam ser recusados.
    ("convite", "algoritmo-obsoleto", seal(A, INVITE, invite_body, alg=-8)),
    ("convite", "cabecalho-nao-protegido", seal(A, INVITE, invite_body, unprotected={4: b"x"})),
    ("convite", "outra-chave-no-cabecalho", seal(A, INVITE, invite_body, kid=ID_B)),
    ("convite", "outro-dominio", seal(A, OFFER, invite_body)),
    ("convite", "papel-trocado", seal(A, GRANT, invite_body)),
    ("convite", "permissao-desconhecida", seal(A, INVITE, invite_body | {5: 7})),
    ("convite", "caminho-desconhecido", seal(A, INVITE, invite_body | {6: 9})),
    ("convite", "campo-desconhecido", seal(A, INVITE, invite_body | {9: 0})),
    ("convite", "chaves-fora-de-ordem", seal(A, INVITE, swapped)),
    ("convite", "sessao-curta", seal(A, INVITE, invite_body | {2: SESSION[:15]})),
]

a, b = sorted([ID_A, ID_B])
mixed = hashlib.sha512(b"kluser-kvm/numero-de-seguranca/v1" + a + b).digest()
number = " ".join("%05d" % (int.from_bytes(mixed[i : i + 5], "big") % 100_000) for i in range(0, 60, 5))

here = pathlib.Path(__file__).parent
with open(here / "vetores.txt", "w", encoding="utf8", newline="\n") as out:
    out.write("# mensagem, resultado esperado, bytes. Gerado por gerar.py.\n")
    out.writelines(f"{name} {expected} {data.hex()}\n" for name, expected, data in rows)
with open(here / "numero-de-seguranca.txt", "w", encoding="utf8", newline="\n") as out:
    out.write(number + "\n")
