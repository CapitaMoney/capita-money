# SPDX-License-Identifier: AGPL-3.0-only
"""Makes the picture model of the app (ADR 0187) out of the open one.

    python3 -m venv /tmp/pm && /tmp/pm/bin/pip install torch transformers pillow
    /tmp/pm/bin/python tools/picture-model/make.py

Writes app/features/market/picture.model (the picture half of TinyCLIP
ViT-8M/16, Microsoft, MIT; weights as whole numbers of one byte, one scale a
row), app/features/market/picture.words (the words of things.js as the text
half sees them) and crates/capita-picture/tests/pattern.bin (what the model
says to a drawn pattern before the rounding: the test compares). Run it again
when things.js gets other words; the model file stays the same then.
Everything is fetched by its pinned revision; nothing of it runs in the app.
"""
import json, re, struct, sys
from pathlib import Path

import torch
from transformers import CLIPModel, CLIPTokenizer

MODEL, REVISION = "wkcn/TinyCLIP-ViT-8M-16-Text-3M-YFCC15M", "a2a8c6eaa2549ad66eb7c31b85022bf58273a26c"
ROOT = Path(__file__).resolve().parents[2]
MARKET = ROOT / "app/features/market"
# How a word is said to the model where the short one means several things.
SAY = {
    "Screen": "computer monitor", "Records": "vinyl records", "Iron": "clothes iron", "Fan": "electric fan", "Pot": "cooking pot", "Pan": "frying pan",
    "Cot": "baby cot", "Pram": "baby stroller", "Glasses": "drinking glasses", "Jumper": "knitted sweater", "Spanners": "wrenches", "Novel": "paperback book",
    "Phone": "mobile phone", "Mixer": "kitchen mixer", "Bag": "handbag", "Cups": "coffee mug", "Plates": "dinner plates", "Shoes": "pair of shoes", "Ball": "sports ball",
    "Bed linen": "folded bed sheets", "Shelf": "bookcase", "Soft toy": "teddy bear", "Table": "wooden table", "Keyboard": "computer keyboard", "Mirror": "mirror with a frame",
    "Racket": "tennis racket", "Plant": "potted house plant", "Hat": "hat", "Films on DVD": "DVD cases", "CDs": "compact discs", "Lamp": "table lamp", "Fabric": "rolls of fabric",
    "Keyboard instrument": "piano keyboard", "Musical instrument": "violin", "Wool": "balls of wool", "Pottery": "handmade pottery", "Screwdrivers": "screwdriver", "Cushion": "pillow",
}
# Words that say nothing about how a thing looks: only to be tapped.
UNSEEN = {"Collection", "Office things", "Decorations", "Craft materials", "Pet things", "Non-fiction book", "Children's shoes"}
SENTENCES = ["a photo of a {}.", "a photo of {} for sale.", "a {} on a table.", "a close-up photo of {}."]


def words():
    text = (MARKET / "things.js").read_text()
    body = re.search(r"export const THINGS = Object\.freeze\(\{(.*?)\n\}\);", text, re.S)[1]
    return [(int(c), w) for c, row in re.findall(r"(\d+): \[(.*?)\]", body) for w in re.findall(r'"(.*?)"', row) if w not in UNSEEN]


def numbers(t):
    return t.detach().to(torch.float32).contiguous().numpy().tobytes()


def small(w):
    """One scale for each row, then whole numbers from -127 to 127."""
    w = w.detach().to(torch.float32).reshape(w.shape[0], -1)
    scale = w.abs().amax(1, keepdim=True) / 127
    scale[scale == 0] = 1
    return numbers(scale) + (w / scale).round().clamp(-127, 127).to(torch.int8).contiguous().numpy().tobytes()


def one(x):
    x = x if torch.is_tensor(x) else x.pooler_output
    return x / x.norm(dim=-1, keepdim=True)


def pattern():
    """A drawn picture everybody can draw again: tests/model.rs has the same lines."""
    p = [[[(x * 7 + y * 3) % 256, (x * y // 16) % 256, 255 if (x // 28 + y // 28) % 2 else 40] for x in range(224)] for y in range(224)]
    x = torch.tensor(p, dtype=torch.float32).permute(2, 0, 1) / 255
    mean, spread = [torch.tensor(v)[:, None, None] for v in ([0.48145466, 0.4578275, 0.40821073], [0.26862954, 0.26130258, 0.27577711])]
    return ((x - mean) / spread)[None]


@torch.no_grad()
def main():
    model = CLIPModel.from_pretrained(MODEL, revision=REVISION).eval()
    v = model.vision_model
    e = v.embeddings
    out = [b"CPM1", numbers(e.class_embedding), small(e.position_embedding.weight), small(e.patch_embedding.weight)]
    level = lambda n: numbers(n.weight) + numbers(n.bias)
    step = lambda n: small(n.weight) + numbers(n.bias)
    out.append(level(v.pre_layrnorm))
    for l in v.encoder.layers:
        a = l.self_attn
        out += [level(l.layer_norm1), step(a.q_proj), step(a.k_proj), step(a.v_proj), step(a.out_proj), level(l.layer_norm2), step(l.mlp.fc1), step(l.mlp.fc2)]
    out += [level(v.post_layernorm), small(model.visual_projection.weight)]
    (MARKET / "picture.model").write_bytes(b"".join(out))

    tokens = CLIPTokenizer.from_pretrained("openai/clip-vit-base-patch16", revision="57c216476eefef5ab752ec549e440a49ae4ae5f3")
    list_ = words()
    said = [SAY.get(w, w.lower()) for _, w in list_]
    near = one(sum(one(model.get_text_features(**tokens([s.format(w) for w in said], return_tensors="pt", padding=True))) for s in SENTENCES))
    head = b"CPW1" + struct.pack("<Hf", len(list_), model.logit_scale.exp().item())
    named = b"".join(struct.pack("<BB", c, len(w.encode())) + w.encode() for c, w in list_)
    (MARKET / "picture.words").write_bytes(head + named + small(near))
    (ROOT / "crates/capita-picture/tests/pattern.bin").write_bytes(numbers(one(model.get_image_features(pixel_values=pattern()))[0]))
    print(len(list_), "words;", *[f"{f}: {(MARKET / f).stat().st_size} bytes;" for f in ("picture.model", "picture.words")])


main()
