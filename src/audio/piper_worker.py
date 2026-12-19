import io
import json
import os
import sys
import wave
from pathlib import Path

model_path = Path(sys.argv[1])
config_path = Path(sys.argv[2])
runtime = Path(os.environ.get("PYTHONPATH", ""))
_DLL_DIRECTORY_HANDLES = []
for candidate in (runtime / "onnxruntime" / "capi", runtime / "piper_tts"):
    if candidate.is_dir() and hasattr(os, "add_dll_directory"):
        _DLL_DIRECTORY_HANDLES.append(os.add_dll_directory(str(candidate)))

try:
    from piper_tts import PiperVoice, SynthesisConfig
    voice = PiperVoice.load(model_path, config_path=config_path, use_cuda=False)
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
        speaker_id = int(request.get("speaker_id", 0))
        if not text:
            raise ValueError("Пустой текст для Piper")
        buffer = io.BytesIO()
        with wave.open(buffer, "wb") as wav_file:
            voice.synthesize_wav(text, wav_file, SynthesisConfig(speaker_id=speaker_id))
        payload = buffer.getvalue()
        sys.stdout.write(json.dumps({"ok": True, "length": len(payload)}) + "\n")
        sys.stdout.flush()
        sys.stdout.buffer.write(payload)
        sys.stdout.buffer.write(b"\n")
        sys.stdout.buffer.flush()
    except Exception as error:
        sys.stdout.write(json.dumps({"ok": False, "error": str(error)}, ensure_ascii=False) + "\n")
        sys.stdout.flush()
