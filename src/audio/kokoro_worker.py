import json
import os
import sys
from pathlib import Path

runtime = Path(os.environ.get("PYTHONPATH", ""))
_DLL_DIRECTORY_HANDLES = []
for candidate in (
    runtime,
    runtime / "onnxruntime" / "capi",
    runtime / "kokoro_onnx",
    runtime / "espeakng_loader",
):
    if candidate.is_dir() and hasattr(os, "add_dll_directory"):
        _DLL_DIRECTORY_HANDLES.append(os.add_dll_directory(str(candidate)))

import numpy as np

model_path = Path(sys.argv[1])
voice_path = Path(sys.argv[2])
voice_id = sys.argv[3]
language = sys.argv[4]
packed_voice_path = voice_path.with_suffix(".npz")

try:
    from kokoro_onnx import Kokoro

    style = np.fromfile(voice_path, dtype="<f4")
    if style.size == 0 or style.size % 256:
        raise ValueError("Файл голоса Kokoro имеет неверный размер")
    style = style.reshape((-1, 1, 256))
    np.savez(packed_voice_path, **{voice_id: style})

    kokoro = Kokoro(str(model_path), str(packed_voice_path))
    sys.stdout.write(json.dumps({"ready": True}, ensure_ascii=False) + "\n")
    sys.stdout.flush()
except Exception as error:
    sys.stdout.write(json.dumps({"ready": False, "error": str(error)}, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    raise SystemExit(1)

for line in sys.stdin:
    try:
        request = json.loads(line)
        text = str(request.get("text", "")).strip()
        if not text:
            raise ValueError("Пустой текст для Kokoro")
        samples, sample_rate = kokoro.create(text, voice=voice_id, speed=1.0, lang=language)
        if sample_rate != 24000:
            raise ValueError(f"Неожиданная частота Kokoro: {sample_rate}")
        pcm = (np.clip(samples, -1.0, 1.0) * 32767.0).round().astype("<i2").tobytes()
        sys.stdout.write(json.dumps({"ok": True, "length": len(pcm)}) + "\n")
        sys.stdout.flush()
        sys.stdout.buffer.write(pcm)
        sys.stdout.buffer.write(b"\n")
        sys.stdout.buffer.flush()
    except Exception as error:
        sys.stdout.write(json.dumps({"ok": False, "error": str(error)}, ensure_ascii=False) + "\n")
        sys.stdout.flush()
