"""Trains the engine's language detector, a small neural network that reads a chat line letter by
letter, and writes it into the engine: engine/src/langid.bin (its weights) and engine/src/lang_model.rs
(its threshold and test results). lang.rs runs it.

    python engine/langid/train.py        (Python 3 with PyTorch)

On the GPU when there is one (about a minute; CUDA_VISIBLE_DEVICES= for the CPU, slower). Reads, beside it:
  data/es_*.txt, data/en_*.txt  chat lines of each language, one a line (invented: MMO chat and
                                everyday messaging, typed the way players type)
  data/pt_*.txt, data/fr_*.txt, data/de_*.txt
                                Portuguese, French and German chat: languages with no voices yet,
                                learnt so that their lines are not taken for Spanish (they stay
                                English), and ready for voices of their own
  data/test*.tsv                labelled lines written apart from the rest ("es", "en", "pt", "fr",
                                "de" or "neutral", a tab, the line): only to report how well it does,
                                never to train
  neutral.txt, names.txt        gaming and chat shorthand every language shares, and WoW's names of
                                places and characters: lines with no language of their own are made
                                up from them for the third class, and they are put into other lines

The network: each byte of the line (UTF-8, lower case, a boundary mark at each end) becomes a vector
of 48; convolutions 3, 5 and 7 bytes wide (128 filters each, ReLU) look at the letters around each
place; the strongest of each filter over the whole line (384) go through a layer of 128 (ReLU) to
an output for each class: English, Spanish, no language, Portuguese, French, German (about 155,000
weights). So it judges every word by how it is spelt, misspelt ones too, and its surroundings, not
by a list.

Training sees every line as players would type it: accents and ¿¡ left off, typos, letters
repeated, gaming shorthand and names put in, cut short. A line is Spanish when the network gives
Spanish more than THRESHOLD, tuned on a tenth of the lines held out, a line wrongly read as Spanish
costing twice one wrongly read as English: anything unclear (no language, shorthand alone) stays
English. lang.rs's forward() must match forward() here.
"""
import random
import struct
import sys
import unicodedata
from pathlib import Path

import torch
import torch.nn as nn
import torch.nn.functional as F

HERE = Path(__file__).resolve().parent
SRC = HERE.parent / "src"
EMBED, FILTERS, WIDTHS, HIDDEN = 48, 128, (3, 5, 7), 128
# On the GPU when there is one (the same result, faster); CUDA_VISIBLE_DEVICES= for the CPU.
DEVICE = torch.device("cuda" if torch.cuda.is_available() else "cpu")
MAX_BYTES = 256
BOUNDARY, PAD = 256, 257
CLASSES = ("en", "es", "neutral", "pt", "fr", "de")  # Spanish second: lang.rs reads its chance
SPANISH_COST = 2.0
SEED = 7

torch.set_num_threads(max(1, torch.get_num_threads()))
torch.manual_seed(SEED)
rng = random.Random(SEED)


def load_jargon():
    words = []
    for line in (HERE / "neutral.txt").read_text(encoding="utf-8").splitlines():
        words += line.split("#", 1)[0].split()
    return words


JARGON = load_jargon()


def load_names():
    names = []
    for line in (HERE / "names.txt").read_text(encoding="utf-8").splitlines():
        names += line.split("#", 1)[0].split()
    return names


NAMES = load_names()
JARGON_SET = set(JARGON)


def normalize(text):
    """As lang.rs's normalize(): lower case, ’ as ', spaces squeezed."""
    text = text.replace("’", "'").lower()
    return " ".join(text.split())


def encode(text):
    data = list(normalize(text).encode("utf-8")[:MAX_BYTES])
    ids = [BOUNDARY] + data + [BOUNDARY]
    while len(ids) < max(WIDTHS):
        ids.append(PAD)
    return ids


class Net(nn.Module):
    def __init__(self):
        super().__init__()
        self.embed = nn.Embedding(258, EMBED)
        self.convs = nn.ModuleList(nn.Conv1d(EMBED, FILTERS, w) for w in WIDTHS)
        self.hidden = nn.Linear(FILTERS * len(WIDTHS), HIDDEN)
        self.out = nn.Linear(HIDDEN, len(CLASSES))

    def forward(self, ids, lengths):
        x = self.embed(ids).transpose(1, 2)  # batch, EMBED, length
        pooled = []
        for w, conv in zip(WIDTHS, self.convs):
            y = F.relu(conv(x))  # batch, FILTERS, length - w + 1
            # Only the places inside each line (the rest is padding of the batch).
            valid = torch.arange(y.shape[2], device=y.device)[None, :] < (lengths - w + 1)[:, None]
            y = y.masked_fill(~valid[:, None, :], 0.0)
            pooled.append(y.max(dim=2).values)
        return self.out(F.relu(self.hidden(torch.cat(pooled, dim=1))))


# ---- What players do to a line ----

ACCENTS = str.maketrans("áàâãéèêëíìîïóòôõúùûüçÁÀÂÃÉÈÊËÍÌÎÏÓÒÔÕÚÙÛÜÇ", "aaaaeeeeiiiioooouuuucAAAAEEEEIIIIOOOOUUUUC")
NAME_PARTS = ["thr", "mor", "kal", "zan", "gor", "lia", "fel", "dra", "nox", "vel", "ash", "bel", "kor",
              "eli", "rha", "tor", "ven", "sha", "gul", "ari", "dan", "osk", "ul", "ra", "is", "on", "ek", "ia"]


def name():
    """A character's or a place's name: one of WoW's, or made up like a player's."""
    if rng.random() < 0.5:
        n = rng.choice(NAMES)
        if rng.random() < 0.3:
            n += " " + rng.choice(NAMES)
    else:
        n = "".join(rng.choice(NAME_PARTS) for _ in range(rng.randint(2, 3)))
    return n if rng.random() < 0.6 else n.lower()


def typo(word):
    if len(word) < 3:
        return word
    i = rng.randrange(len(word) - 1)
    kind = rng.random()
    if kind < 0.3:
        return word[:i] + word[i + 1] + word[i] + word[i + 2:]
    if kind < 0.6:
        return word[:i] + word[i + 1:]
    if kind < 0.8:
        return word[:i] + word[i] + word[i:]
    return word[:i] + rng.choice("aeiourstnl") + word[i + 1:]


def neutral_line():
    """A line with no language of its own: shorthand, acronyms, names, numbers, faces."""
    pieces = []
    for _ in range(rng.choice([1, 1, 1, 2, 2, 3, 4])):
        kind = rng.random()
        if kind < 0.55:
            pieces.append(rng.choice(JARGON))
        elif kind < 0.72:
            pieces.append(name())
        elif kind < 0.82:
            pieces.append(rng.choice(["5", "10", "50g", "1g", "20s", "2", "+1", "1/5", "3/5", "x2", "100", "30g"]))
        elif kind < 0.92:
            pieces.append(rng.choice([":)", ":D", "xD", "XD", "^^", "<3", ":P", ";)", "o/", "??", "!!", "..."]))
        else:
            pieces.append(rng.choice(JARGON).upper())
    line = " ".join(pieces)
    if rng.random() < 0.2:
        line += rng.choice(["?", "!", " ?", "!!", "..."])
    return line


def roughen(line, label):
    """A line as typed in game: some of what players do to it."""
    if label == "de":
        # Umlauts typed out ("fuer", "schoen") or left off ("fur"), ß as ss.
        if rng.random() < 0.35:
            line = line.replace("ä", "ae").replace("ö", "oe").replace("ü", "ue").replace("ß", "ss")
        elif rng.random() < 0.5:
            line = line.translate(ACCENTS).replace("ß", "ss")
    if label in ("es", "pt", "fr"):
        if rng.random() < 0.6:
            line = line.translate(ACCENTS)
        if rng.random() < 0.6:
            line = line.replace("¿", "").replace("¡", "")
        if rng.random() < 0.3:
            line = line.replace("ñ", "n")
    words = line.split()
    if not words:
        return line, label
    if rng.random() < 0.3:
        i = rng.randrange(len(words))
        words[i] = typo(words[i])
    if rng.random() < 0.25:
        words.insert(rng.randrange(len(words) + 1), rng.choice(JARGON))
    if rng.random() < 0.12:
        words.insert(rng.randrange(len(words) + 1), name())
    if rng.random() < 0.08:
        i = rng.randrange(len(words))
        if words[i][-1:].isalpha():
            words[i] += words[i][-1] * rng.randint(2, 4)
    if rng.random() < 0.2 and len(words) > 2:
        start = rng.randrange(len(words) - 1)
        words = words[start:start + rng.randint(2, 3)]
        # Cut down to shorthand only, it has no language any more.
        if all(w.strip("?!.,").lower() in JARGON_SET for w in words):
            label = "neutral"
    return " ".join(words), label


def read(pattern):
    lines = []
    for path in sorted((HERE / "data").glob(pattern)):
        lines += [l.strip() for l in path.read_text(encoding="utf-8").splitlines() if l.strip()]
    return lines


def batches(samples, size):
    rng.shuffle(samples)
    for at in range(0, len(samples), size):
        chunk = samples[at:at + size]
        encoded = [encode(text) for text, _ in chunk]
        length = max(len(e) for e in encoded)
        ids = torch.tensor([e + [PAD] * (length - len(e)) for e in encoded])
        lengths = torch.tensor([len(e) for e in encoded])
        labels = torch.tensor([CLASSES.index(label) for _, label in chunk])
        yield ids.to(DEVICE), lengths.to(DEVICE), labels.to(DEVICE)


def spanish_probability(net, lines):
    net.eval()
    out = []
    with torch.no_grad():
        for at in range(0, len(lines), 256):
            chunk = [encode(l) for l in lines[at:at + 256]]
            length = max(len(e) for e in chunk)
            ids = torch.tensor([e + [PAD] * (length - len(e)) for e in chunk])
            lengths = torch.tensor([len(e) for e in chunk])
            out += F.softmax(net(ids.to(DEVICE), lengths.to(DEVICE)), dim=1)[:, 1].tolist()
    net.train()
    return out


def tune(net, dev):
    probs = spanish_probability(net, [l for l, _ in dev])
    best = None
    for step in range(50, 100):
        threshold = step / 100
        cost = 0.0
        for p, (_, label) in zip(probs, dev):
            spanish = p > threshold
            if spanish != (label == "es"):
                cost += SPANISH_COST if spanish else 1.0
        if best is None or cost < best[0]:
            best = (cost, threshold)
    return best[1], best[0]


def export(net, threshold, right, total, wrong_spanish):
    sd = {k: v.detach().float().cpu().contiguous() for k, v in net.state_dict().items()}
    blob = bytearray(b"SPLID1\0\0")
    blob += struct.pack("<6I", 258, EMBED, FILTERS, len(WIDTHS), HIDDEN, len(CLASSES))
    blob += struct.pack(f"<{len(WIDTHS)}I", *WIDTHS)
    order = ["embed.weight"]
    for i in range(len(WIDTHS)):
        order += [f"convs.{i}.weight", f"convs.{i}.bias"]
    order += ["hidden.weight", "hidden.bias", "out.weight", "out.bias"]
    for key in order:
        blob += struct.pack(f"<{sd[key].numel()}f", *sd[key].flatten().tolist())
    (SRC / "langid.bin").write_bytes(bytes(blob))
    rs = [
        "// Written by engine/langid/train.py: do not edit. The network's weights are in langid.bin.",
        "",
        "/// Above this chance of Spanish a line is Spanish, tuned on held-out lines.",
        f"pub const THRESHOLD: f32 = {threshold};",
        "/// The labelled test lines: how many right, how many read in Spanish wrongly (lang.rs's test).",
        "#[allow(dead_code)]",
        f"pub const TEST_RIGHT: usize = {right};",
        "#[allow(dead_code)]",
        f"pub const TEST_TOTAL: usize = {total};",
        "#[allow(dead_code)]",
        f"pub const TEST_WRONG_SPANISH: usize = {wrong_spanish};",
    ]
    (SRC / "lang_model.rs").write_text("\n".join(rs) + "\n", encoding="utf-8", newline="\n")
    return len(blob)


def main():
    es, en, pt, fr, de = read("es_*.txt"), read("en_*.txt"), read("pt_*.txt"), read("fr_*.txt"), read("de_*.txt")
    if not (es and en and pt and fr and de):
        sys.exit("no training lines in data/ (es_*.txt, en_*.txt, pt_*.txt, fr_*.txt, de_*.txt)")
    neutral = [neutral_line() for _ in range((len(es) + len(en)) // 3)]
    lines = ([(l, "es") for l in es] + [(l, "en") for l in en] + [(l, "pt") for l in pt] + [(l, "fr") for l in fr] + [(l, "de") for l in de]
             + [(l, "neutral") for l in neutral])
    rng.shuffle(lines)
    cut = len(lines) // 10
    dev, train = [roughen(l, lab) for l, lab in lines[:cut]], lines[cut:]

    net = Net().to(DEVICE)
    print(f"training on {DEVICE}", flush=True)
    opt = torch.optim.AdamW(net.parameters(), lr=3e-3, weight_decay=1e-4)
    counts = {c: sum(1 for _, lab in train if lab == c) for c in CLASSES}
    weights = torch.tensor([len(train) / (len(CLASSES) * counts[c]) for c in CLASSES], device=DEVICE)
    epochs = 50
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, max_lr=3e-3, total_steps=epochs * (len(train) // 64 + 1))
    best = (None, None)
    for epoch in range(epochs):
        # Each pass sees each line roughened anew, and the made-up lines made anew.
        samples = [roughen(l, lab) if lab != "neutral" else (neutral_line(), "neutral") for l, lab in train]
        total_loss = 0.0
        for ids, lengths, labels in batches(samples, 64):
            loss = F.cross_entropy(net(ids, lengths), labels, weight=weights, label_smoothing=0.05)
            opt.zero_grad()
            loss.backward()
            opt.step()
            sched.step()
            total_loss += loss.item()
        threshold, cost = tune(net, dev)
        if best[0] is None or cost <= best[0]:
            best = (cost, {k: v.clone() for k, v in net.state_dict().items()})
        print(f"epoch {epoch + 1:2}: loss {total_loss:.1f}, dev cost {cost:.1f} at {threshold}", flush=True)
    net.load_state_dict(best[1])
    threshold, cost = tune(net, dev)

    right = total = wrong_spanish = 0
    misses = []
    rows = []
    for test in sorted((HERE / "data").glob("test*.tsv")):
        rows += [l.split("\t", 1) for l in test.read_text(encoding="utf-8").splitlines() if "\t" in l]
    if rows:
        probs = spanish_probability(net, [chat for _, chat in rows])
        for (label, chat), p in zip(rows, probs):
            spanish = p > threshold
            total += 1
            if spanish == (label == "es"):
                right += 1
            else:
                wrong_spanish += spanish
                misses.append((label, p, chat))
    size = export(net, threshold, right, total, wrong_spanish)
    params = sum(p.numel() for p in net.parameters())
    print(f"trained on {len(es)} es, {len(en)} en, {len(pt)} pt, {len(fr)} fr, {len(de)} de and {len(neutral)} made-up lines without language: "
          f"{params} weights ({size // 1024} KB), threshold {threshold} (dev cost {cost})")
    if total:
        print(f"test set: {right} of {total} right ({100 * right / total:.1f}%), "
              f"{wrong_spanish} read in Spanish that should not be")
        by = {}
        for label, _, _ in misses:
            by[label] = by.get(label, 0) + 1
        print("  missed by label: " + ", ".join(f"{k} {v}" for k, v in sorted(by.items())))
        if "-v" in sys.argv:
            for label, p, chat in sorted(misses):
                print(f"  {label:8} {p:5.2f}  {chat}")


if __name__ == "__main__":
    main()
