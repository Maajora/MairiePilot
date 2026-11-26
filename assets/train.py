"""LoRA fine-tuning for MairiePilot.

Takes a base model from Hugging Face and a file of example conversations,
trains a LoRA adapter on them, merges the adapter into the model and converts
the result to a GGUF file that Ollama can import.

Runs on NVIDIA GPUs (CUDA), Apple Silicon (MPS) or, slowly, on the CPU.
Progress is reported as lines starting with "@@" followed by JSON, which the
app reads; everything else on stdout/stderr is treated as log output.
"""
import argparse
import io
import json
import math
import os
import random
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

# Pinned to a fixed release so the converter cannot change underneath the app.
LLAMA_CPP_ARCHIVE = "https://github.com/ggml-org/llama.cpp/archive/refs/tags/v0.9.0.tar.gz"


def emit(phase, pct=None, **extra):
    print("@@" + json.dumps({"phase": phase, "pct": pct, **extra}), flush=True)


def ensure_converter(target: Path) -> Path:
    """Fetch llama.cpp's GGUF converter (a Python script plus its gguf library)."""
    script = target / "convert_hf_to_gguf.py"
    if script.exists():
        return script
    emit("Fetching the GGUF converter", 0)
    target.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(LLAMA_CPP_ARCHIVE, timeout=120) as response:
        data = response.read()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive.getmembers():
            parts = Path(member.name).parts[1:]  # drop the top-level folder
            if not parts or not member.isfile():
                continue
            wanted = parts[0] in ("gguf-py", "conversion") or (len(parts) == 1 and parts[0].endswith(".py"))
            if not wanted or ".." in parts:
                continue
            destination = target.joinpath(*parts)
            destination.parent.mkdir(parents=True, exist_ok=True)
            with archive.extractfile(member) as source, open(destination, "wb") as out:
                out.write(source.read())
    if not script.exists():
        raise RuntimeError("The GGUF converter could not be downloaded.")
    return script


def load_examples(path: Path):
    rows = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line)["messages"])
    return rows


def encode(tokenizer, messages, max_len):
    """Token ids for a conversation, with the loss applied only to the final
    assistant reply (the part the model should learn to produce)."""
    full = tokenizer.apply_chat_template(messages, tokenize=False)
    prompt = tokenizer.apply_chat_template(messages[:-1], tokenize=False, add_generation_prompt=True)
    full_ids = tokenizer(full, add_special_tokens=False)["input_ids"][:max_len]
    prompt_len = len(tokenizer(prompt, add_special_tokens=False)["input_ids"])
    if not full.startswith(prompt) or prompt_len >= len(full_ids):
        prompt_len = 0  # unusual template: fall back to learning the whole text
    labels = [-100] * prompt_len + full_ids[prompt_len:]
    return full_ids, labels


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", required=True, help="Hugging Face repo of the base model")
    parser.add_argument("--data", required=True, help="JSONL file, one {'messages': [...]} per line")
    parser.add_argument("--out", required=True, help="Working directory for this run")
    parser.add_argument("--converter", required=True, help="Directory where the GGUF converter is kept")
    parser.add_argument("--epochs", type=float, default=3)
    parser.add_argument("--lr", type=float, default=2e-4)
    parser.add_argument("--rank", type=int, default=16)
    parser.add_argument("--max-len", type=int, default=1024)
    args = parser.parse_args()

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    converter = ensure_converter(Path(args.converter))

    emit("Loading the training libraries", 0)
    import torch
    from peft import LoraConfig, get_peft_model
    from transformers import AutoModelForCausalLM, AutoTokenizer

    if torch.cuda.is_available():
        device, dtype = "cuda", torch.bfloat16
    elif getattr(torch.backends, "mps", None) and torch.backends.mps.is_available():
        device, dtype = "mps", torch.float32  # half precision is unstable for training on MPS
    else:
        device, dtype = "cpu", torch.float32
    emit("Downloading the base model", 0, device=device)

    tokenizer = AutoTokenizer.from_pretrained(args.base)
    model = AutoModelForCausalLM.from_pretrained(args.base, torch_dtype=dtype)
    model.to(device)

    examples = load_examples(Path(args.data))
    encoded = [encode(tokenizer, m, args.max_len) for m in examples]
    if not encoded:
        raise RuntimeError("The dataset is empty.")

    model = get_peft_model(
        model,
        LoraConfig(
            r=args.rank,
            lora_alpha=args.rank * 2,
            lora_dropout=0.05,
            target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"],
            task_type="CAUSAL_LM",
        ),
    )
    model.train()
    params = [p for p in model.parameters() if p.requires_grad]
    optimizer = torch.optim.AdamW(params, lr=args.lr, weight_decay=0.0)

    accumulate = 4 if len(encoded) >= 16 else 1
    total_steps = max(1, math.ceil(len(encoded) * args.epochs))
    order = []
    while len(order) < total_steps:
        epoch = list(range(len(encoded)))
        random.shuffle(epoch)
        order.extend(epoch)
    order = order[:total_steps]

    emit("Training", 0, steps=total_steps, device=device)
    running = None
    for step, idx in enumerate(order, start=1):
        ids, labels = encoded[idx]
        input_ids = torch.tensor([ids], device=device)
        target = torch.tensor([labels], device=device)
        loss = model(input_ids=input_ids, labels=target).loss
        if not torch.isfinite(loss):
            raise RuntimeError("Training diverged (loss is not a number). Try a lower learning rate.")
        (loss / accumulate).backward()
        if step % accumulate == 0 or step == total_steps:
            # Linear decay of the learning rate over the run.
            for group in optimizer.param_groups:
                group["lr"] = args.lr * max(0.1, 1 - step / total_steps)
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            optimizer.step()
            optimizer.zero_grad()
        value = loss.item()
        running = value if running is None else running * 0.9 + value * 0.1
        emit("Training", round(step / total_steps * 100, 1), step=step, steps=total_steps, loss=round(running, 4))

    emit("Merging what was learned into the model", None)
    merged = model.merge_and_unload()
    merged.to("cpu")
    merged_dir = out / "merged"
    merged.save_pretrained(merged_dir, safe_serialization=True)
    tokenizer.save_pretrained(merged_dir)
    del model, merged

    emit("Converting to GGUF", None)
    gguf = out / "model-f16.gguf"
    result = subprocess.run(
        [sys.executable, str(converter), str(merged_dir), "--outfile", str(gguf), "--outtype", "f16"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    if result.returncode != 0 or not gguf.exists():
        print(result.stdout[-4000:])
        raise RuntimeError("Converting the model to GGUF failed; see the log above.")

    emit("Converted", 100, gguf=str(gguf), finalLoss=round(running, 4))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # reported to the app, which shows it to the user
        emit("failed", None, error=str(error))
        raise
