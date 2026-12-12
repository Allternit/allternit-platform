"""
Speech narration — shared local synthesis by default, explicit legacy adapters.

The default adapter is the shared local Speech synthesizer. Legacy Piper, Coqui,
OpenAI and ElevenLabs adapters run only when selected explicitly. They are not
an automatic fallback chain.

Configuration via environment variables:
- TTS_PROVIDER: "speech" (default) | "elevenlabs" | "openai" | "coqui" | "piper"
- ALLTERNIT_SPEECH_URL / ALLTERNIT_SPEECH_TOKEN / ALLTERNIT_SPEECH_VOICE
- ELEVENLABS_API_KEY
- OPENAI_API_KEY (reused from Allternit pipeline)
- PIPER_MODEL_PATH
"""

import os
import io
import wave
import uuid
import asyncio
import subprocess
from typing import Optional
import httpx

DATA_DIR = os.path.expanduser("~/.allternit/services/open-notebook/data")
os.makedirs(DATA_DIR, exist_ok=True)


class TTSService:
    def __init__(self):
        self.provider = os.getenv("TTS_PROVIDER", "speech").lower()
        self.speech_url = os.getenv("ALLTERNIT_SPEECH_URL", "http://127.0.0.1:8001").rstrip("/")
        self.elevenlabs_key = os.getenv("ELEVENLABS_API_KEY")
        self.openai_key = os.getenv("OPENAI_API_KEY")
        self.piper_model = os.getenv("PIPER_MODEL_PATH", "")

    async def generate(self, text: str, speakers: int = 2, style: str = "conversational") -> str:
        """Generate audio from text. Returns file URL/path."""
        if self.provider == "speech":
            return await self._generate_speech(text)
        if self.provider == "elevenlabs":
            if not self.elevenlabs_key:
                raise RuntimeError("The explicitly selected ElevenLabs provider needs its key.")
            return await self._generate_elevenlabs(text)
        if self.provider == "openai":
            if not self.openai_key:
                raise RuntimeError("The explicitly selected OpenAI provider needs its key.")
            return await self._generate_openai(text)
        if self.provider == "coqui":
            return await self._generate_coqui(text)
        if self.provider == "piper":
            return await self._generate_piper(text)
        raise ValueError("Unknown Speech synthesis adapter. Choose speech, piper, coqui, openai or elevenlabs.")

    async def _generate_speech(self, text: str) -> str:
        """Narration through the same local Speech synthesizer as conversation.

        Legacy providers remain explicit opt-ins. No paid fallback is attempted.
        ALLTERNIT_SPEECH_URL is operator configuration on the notebook host,
        never a browser loopback assumption or a user-supplied request URL.
        """
        if not text.strip() or len(text) > 64000:
            raise ValueError("Speech narration needs between 1 and 64,000 characters; split longer material.")
        token = os.getenv("ALLTERNIT_SPEECH_TOKEN")
        headers = {"Authorization": f"Bearer {token}"} if token else {}
        audio = bytearray()
        async with httpx.AsyncClient(timeout=300.0, follow_redirects=False) as client:
            async with client.stream(
                "POST", f"{self.speech_url}/v1/tts", headers=headers,
                json={"text": text, "voice": os.getenv("ALLTERNIT_SPEECH_VOICE", "af_heart"), "format": "wav"},
            ) as response:
                response.raise_for_status()
                async for chunk in response.aiter_bytes():
                    if len(audio) + len(chunk) > 128 * 1024 * 1024:
                        raise ValueError("Speech narration exceeded the audio size limit.")
                    audio.extend(chunk)
        with wave.open(io.BytesIO(audio), "rb") as wav:
            if wav.getnframes() == 0 or wav.getsampwidth() != 2:
                raise ValueError("Speech returned empty or unsupported audio.")
        output_path = os.path.join(DATA_DIR, f"podcast_{uuid.uuid4().hex}.wav")
        with open(output_path, "wb") as output:
            output.write(audio)
        return f"/data/{os.path.basename(output_path)}"

    async def _generate_elevenlabs(self, text: str) -> str:
        """ElevenLabs multilingual v2."""
        voice_id = os.getenv("ELEVENLABS_VOICE_ID", "21m00Tcm4TlvDq8ikWAM")
        output_path = os.path.join(DATA_DIR, f"podcast_{uuid.uuid4().hex}.mp3")
        
        async with httpx.AsyncClient() as client:
            response = await client.post(
                f"https://api.elevenlabs.io/v1/text-to-speech/{voice_id}",
                headers={
                    "xi-api-key": self.elevenlabs_key,
                    "Content-Type": "application/json",
                },
                json={
                    "text": text[:5000],  # ElevenLabs limit
                    "model_id": "eleven_multilingual_v2",
                    "voice_settings": {
                        "stability": 0.5,
                        "similarity_boost": 0.75,
                    },
                },
                timeout=120.0,
            )
            response.raise_for_status()
            
            with open(output_path, "wb") as f:
                f.write(response.content)
        
        return f"/data/{os.path.basename(output_path)}"

    async def _generate_openai(self, text: str) -> str:
        """OpenAI TTS (tts-1-hd)."""
        output_path = os.path.join(DATA_DIR, f"podcast_{uuid.uuid4().hex}.mp3")
        
        async with httpx.AsyncClient() as client:
            response = await client.post(
                "https://api.openai.com/v1/audio/speech",
                headers={
                    "Authorization": f"Bearer {self.openai_key}",
                    "Content-Type": "application/json",
                },
                json={
                    "model": "tts-1-hd",
                    "input": text[:4096],  # OpenAI limit
                    "voice": "onyx",
                    "response_format": "mp3",
                },
                timeout=120.0,
            )
            response.raise_for_status()
            
            with open(output_path, "wb") as f:
                f.write(response.content)
        
        return f"/data/{os.path.basename(output_path)}"

    async def _generate_coqui(self, text: str) -> str:
        """Coqui TTS — open source, local inference."""
        output_path = os.path.join(DATA_DIR, f"podcast_{uuid.uuid4().hex}.wav")
        
        # Run Coqui TTS via subprocess
        # Requires: pip install TTS
        proc = await asyncio.create_subprocess_exec(
            "python", "-m", "TTS",
            "--text", text[:5000],
            "--out_path", output_path,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        stdout, stderr = await proc.communicate()
        
        if proc.returncode != 0:
            raise RuntimeError(f"Coqui TTS failed: {stderr.decode()}")
        
        return f"/data/{os.path.basename(output_path)}"

    async def _generate_piper(self, text: str) -> str:
        """Piper TTS — ultra-lightweight, runs on CPU, no GPU needed."""
        output_path = os.path.join(DATA_DIR, f"podcast_{uuid.uuid4().hex}.wav")
        
        # Piper reads from stdin, writes WAV to stdout
        # Requires: piper-tts binary + voice model
        piper_bin = os.getenv("PIPER_BIN", "piper")
        model_path = self.piper_model or os.path.expanduser("~/.local/share/piper/voices/en_US-lessac-medium.onnx")
        
        if not os.path.exists(model_path):
            # Fallback: return placeholder with instructions
            raise FileNotFoundError(
                f"Piper model not found at {model_path}. "
                "Install: brew install piper-tts && download a voice model."
            )
        
        proc = await asyncio.create_subprocess_exec(
            piper_bin,
            "--model", model_path,
            "--output_file", output_path,
            stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        stdout, stderr = await proc.communicate(input=text[:5000].encode())
        
        if proc.returncode != 0:
            raise RuntimeError(f"Piper TTS failed: {stderr.decode()}")
        
        return f"/data/{os.path.basename(output_path)}"

    def get_available_providers(self) -> list:
        """Return list of available TTS providers based on config."""
        # Supported/configured adapters, not a live health check.
        providers = ["speech"]
        if self.elevenlabs_key:
            providers.append("elevenlabs")
        if self.openai_key:
            providers.append("openai")
        providers.append("coqui")
        providers.append("piper")
        return providers


tts_service = TTSService()
