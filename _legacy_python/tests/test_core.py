import json
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import yt_dlp

import config
import downloader
import queue_manager
import url_utils


class TestUrlUtils(unittest.TestCase):
    def test_extrair_links_variados(self):
        texto = (
            "Olha esses:\n"
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ,\n"
            "https://youtube.com/shorts/abc123XYZ\n"
            "https://music.youtube.com/watch?v=xyz987\n"
            "https://www.instagram.com/share/reel/abc123/\n"
            "https://www.facebook.com/share/r/123456/\n"
            "https://fb.watch/abcdEF123/\n"
            "https://vm.tiktok.com/ZM12345/\n"
            "https://www.tiktok.com/@user.name/video/7123456789012345678.\n"
        )
        links = url_utils.extrair_links(texto)
        self.assertEqual(len(links), 8)
        self.assertEqual(url_utils.identificar_plataforma(links[0]), "YouTube")
        self.assertEqual(url_utils.identificar_plataforma(links[3]), "Instagram")
        self.assertEqual(url_utils.identificar_plataforma(links[4]), "Facebook")
        self.assertEqual(url_utils.identificar_plataforma(links[6]), "TikTok")

    def test_rejeita_texto_comum(self):
        self.assertEqual(url_utils.extrair_links("Oi bom dia, manda aquela musica"), [])
        self.assertEqual(url_utils.extrair_links("https://example.com/qualquer", permitir_genericos=False), [])
        self.assertEqual(
            url_utils.extrair_links("https://example.com/qualquer", permitir_genericos=True),
            ["https://example.com/qualquer"],
        )

    def test_eh_playlist(self):
        self.assertTrue(url_utils.eh_playlist("https://www.youtube.com/playlist?list=PL123"))
        self.assertTrue(url_utils.eh_playlist("https://www.youtube.com/watch?v=abc&list=PL123"))
        self.assertTrue(url_utils.eh_playlist("https://www.youtube.com/@Canal/videos"))
        self.assertFalse(url_utils.eh_playlist("https://www.youtube.com/watch?v=dQw4w9WgXcQ"))


class TestConfig(unittest.TestCase):
    def test_load_save_config(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg_path = Path(tmp) / "config.json"
            cfg = config.load_config(cfg_path)
            self.assertEqual(cfg["clipboard_mode"], "popup")
            self.assertEqual(cfg["max_concurrent_downloads"], 2)

            cfg["clipboard_mode"] = "silent"
            cfg["max_concurrent_downloads"] = 1
            config.save_config(cfg, cfg_path)

            reloaded = config.load_config(cfg_path)
            self.assertEqual(reloaded["clipboard_mode"], "silent")
            self.assertEqual(reloaded["max_concurrent_downloads"], 1)


class TestDownloader(unittest.TestCase):
    def test_sanitizar_texto(self):
        self.assertEqual(downloader.sanitizar_texto("João & Maria - Ao Vivo! 🎵"), "Joao Maria - Ao Vivo")

    def test_smart_remux_vs_transcode(self):
        # Tier 1: .mp4 + h264 + aac <= 1080p deve pular o ffmpeg completamente (zero-copy)
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            with mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._inspecionar_codecs", return_value=("h264", "aac", 720)), \
                 mock.patch("downloader.subprocess.run") as mock_run:

                def fake_extract(url, download=True):
                    outtmpl = mock_ydl.call_args.args[0]["outtmpl"]
                    raw_path = Path(outtmpl.replace("%(ext)s", "mp4"))
                    raw_path.write_bytes(b"fakevideo")
                    return {"title": "Teste Tier 1"}

                mock_ydl.return_value.__enter__.return_value.extract_info.side_effect = fake_extract

                res = downloader._baixar_mp4_universal("https://youtube.com/watch?v=123", pasta)
                self.assertIsNotNone(res)
                self.assertTrue(res.exists())
                self.assertEqual(res.read_bytes(), b"fakevideo")
                mock_run.assert_not_called()

    def test_tier2_h264_opus_copia_video_e_converte_audio(self):
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            with mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._inspecionar_codecs", return_value=("h264", "opus", 720)), \
                 mock.patch("downloader.subprocess.run") as mock_run:

                def fake_extract(url, download=True):
                    outtmpl = mock_ydl.call_args.args[0]["outtmpl"]
                    raw_path = Path(outtmpl.replace("%(ext)s", "mkv"))
                    raw_path.write_bytes(b"fakevideo")
                    return {"title": "Teste Tier 2"}

                mock_ydl.return_value.__enter__.return_value.extract_info.side_effect = fake_extract

                def fake_ffmpeg(cmd, **kwargs):
                    Path(cmd[-1]).write_bytes(b"tier2mp4")
                    return mock.Mock(returncode=0)

                mock_run.side_effect = fake_ffmpeg
                res = downloader._baixar_mp4_universal("https://youtube.com/watch?v=123", pasta)
                self.assertIsNotNone(res)
                self.assertTrue(res.exists())
                cmd = mock_run.call_args.args[0]
                self.assertIn("-c:v", cmd)
                self.assertEqual(cmd[cmd.index("-c:v") + 1], "copy")
                self.assertIn("-c:a", cmd)
                self.assertEqual(cmd[cmd.index("-c:a") + 1], "aac")
                self.assertIn("-threads", cmd)
                self.assertNotIn("-movflags", cmd)

    def test_tier3_transcodifica_com_encoder_gpu_detectado(self):
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            with mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._inspecionar_codecs", return_value=("vp9", "opus", 720)), \
                 mock.patch("downloader._detectar_encoder_h264", return_value="h264_amf"), \
                 mock.patch("downloader.subprocess.run") as mock_run:

                def fake_extract(url, download=True):
                    outtmpl = mock_ydl.call_args.args[0]["outtmpl"]
                    raw_path = Path(outtmpl.replace("%(ext)s", "webm"))
                    raw_path.write_bytes(b"fakewebm")
                    return {"title": "Teste Tier 3"}

                mock_ydl.return_value.__enter__.return_value.extract_info.side_effect = fake_extract

                def fake_ffmpeg(cmd, **kwargs):
                    Path(cmd[-1]).write_bytes(b"tier3mp4")
                    return mock.Mock(returncode=0)

                mock_run.side_effect = fake_ffmpeg
                res = downloader._baixar_mp4_universal("https://youtube.com/watch?v=123", pasta)
                self.assertIsNotNone(res)
                self.assertTrue(res.exists())
                cmd = mock_run.call_args.args[0]
                self.assertIn("-c:v", cmd)
                self.assertEqual(cmd[cmd.index("-c:v") + 1], "h264_amf")
                self.assertIn("-threads", cmd)
                self.assertNotIn("-movflags", cmd)

    def test_detectar_encoder_h264_cache_e_fallback(self):
        downloader._ENCODER_H264_CACHE = None
        try:
            with mock.patch("downloader.subprocess.run", return_value=mock.Mock(returncode=1)) as mock_run:
                enc1 = downloader._detectar_encoder_h264()
                enc2 = downloader._detectar_encoder_h264()
                self.assertEqual(enc1, "libx264")
                self.assertEqual(enc2, "libx264")
                self.assertEqual(mock_run.call_count, len(downloader._ENCODERS_H264_GPU))

            downloader._ENCODER_H264_CACHE = None
            with mock.patch("downloader.subprocess.run", return_value=mock.Mock(returncode=0)) as mock_run:
                enc = downloader._detectar_encoder_h264()
                self.assertEqual(enc, "h264_amf")
                self.assertEqual(mock_run.call_count, 1)
        finally:
            downloader._ENCODER_H264_CACHE = None

    def test_cookie_fallback_no_baixar_mp3(self):
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            cookies_fake = Path(tmp) / "cookies.txt"
            cookies_fake.write_text("# Netscape HTTP Cookie File\n", encoding="utf-8")

            tentativas = []
            with mock.patch("downloader._opcoes_cookies", return_value={"cookiefile": str(cookies_fake)}), \
                 mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._converter_para_mp3") as mock_conv:

                def ydl_factory(opts):
                    tentativas.append("cookiefile" in opts)
                    inst = mock.MagicMock()
                    if len(tentativas) == 1:
                        inst.__enter__.return_value.extract_info.side_effect = yt_dlp.utils.DownloadError(
                            "Sign in to confirm you're not a bot"
                        )
                    else:
                        def ok_extract(url, download=True):
                            raw_path = Path(opts["outtmpl"].replace("%(ext)s", "m4a"))
                            raw_path.write_bytes(b"audio")
                            return {"title": "Musica Teste"}

                        inst.__enter__.return_value.extract_info.side_effect = ok_extract
                    return inst

                mock_ydl.side_effect = ydl_factory
                mock_conv.side_effect = lambda src, dst: (dst.write_bytes(b"mp3"), True)[1]

                res = downloader._baixar_mp3("https://www.youtube.com/watch?v=abc", pasta, "")
                self.assertIsNotNone(res)
                self.assertEqual(tentativas, [False, True])

    def test_fallback_audio_direto_quando_nao_identifica(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_out = Path(tmp) / "direto.mp3"
            fake_out.write_bytes(b"mp3")
            with mock.patch("downloader.identificar_musica_instagram", return_value=None), \
                 mock.patch("downloader._baixar_mp3", return_value=fake_out) as mock_dl:
                res = downloader.processar_link(
                    "https://www.instagram.com/reel/xyz/",
                    tmp,
                    cliente="Teste",
                    formato="MP3",
                    fallback_direct_audio=True,
                )
                self.assertEqual(res, fake_out)
                mock_dl.assert_called_once()

    def test_expandir_playlist_com_e_sem_limite(self):
        fake_info = {
            "title": "Sertanejo Top 2026!",
            "entries": [
                {"id": "v1"},
                {"webpage_url": "https://www.youtube.com/watch?v=v2"},
                {"id": "v3"},
            ],
        }
        with mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl:
            mock_ydl.return_value.__enter__.return_value.extract_info.return_value = fake_info
            titulo, urls_all = downloader.expandir_playlist("https://youtube.com/playlist?list=PL1")
            self.assertEqual(titulo, "Sertanejo Top 2026")
            self.assertEqual(len(urls_all), 3)

            _, urls_top2 = downloader.expandir_playlist("https://youtube.com/playlist?list=PL1", limite=2)
            self.assertEqual(len(urls_top2), 2)
            opts_used = mock_ydl.call_args.args[0]
            self.assertEqual(opts_used.get("playlistend"), 2)

    def test_opcoes_ytdlp_js_runtimes_node(self):
        with mock.patch("downloader.shutil.which", return_value="C:\\Program Files\\nodejs\\node.EXE"), \
             mock.patch("downloader._opcoes_cookies", return_value={}):
            opts = downloader._opcoes_ytdlp({"quiet": True})
            self.assertEqual(opts.get("js_runtimes"), {"node": {"path": "C:\\Program Files\\nodejs\\node.EXE"}})
            self.assertEqual(opts.get("remote_components"), ["ejs:github"])

        with mock.patch("downloader.shutil.which", return_value=None), \
             mock.patch("downloader._opcoes_cookies", return_value={}):
            opts = downloader._opcoes_ytdlp({"quiet": True})
            self.assertNotIn("js_runtimes", opts)
            self.assertNotIn("remote_components", opts)

    def test_mp4_fallback_cookies_e_player_client_youtube(self):
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            cookies_fake = Path(tmp) / "cookies.txt"
            cookies_fake.write_text("# Netscape HTTP Cookie File\n", encoding="utf-8")

            tentativas = []
            with mock.patch("downloader._opcoes_cookies", return_value={"cookiefile": str(cookies_fake)}), \
                 mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._inspecionar_codecs", return_value=("h264", "aac", 720)), \
                 mock.patch("downloader.subprocess.run") as mock_run:

                def ydl_factory(opts):
                    tentativas.append((
                        "cookiefile" in opts,
                        opts.get("extractor_args", {}).get("youtube", {}).get("player_client"),
                    ))
                    inst = mock.MagicMock()
                    if len(tentativas) == 1:
                        inst.__enter__.return_value.extract_info.side_effect = yt_dlp.utils.DownloadError(
                            "HTTP Error 403: Forbidden"
                        )
                    elif len(tentativas) == 2:
                        inst.__enter__.return_value.extract_info.side_effect = yt_dlp.utils.DownloadError(
                            "Requested format is not available"
                        )
                    else:
                        def ok_extract(url, download=True):
                            raw_path = Path(opts["outtmpl"].replace("%(ext)s", "mp4"))
                            raw_path.write_bytes(b"video")
                            return {"title": "Video Fallback"}

                        inst.__enter__.return_value.extract_info.side_effect = ok_extract
                    return inst

                mock_ydl.side_effect = ydl_factory
                mock_run.side_effect = lambda cmd, **kw: (Path(cmd[-1]).write_bytes(b"remux"), mock.Mock(returncode=0))[1]

                res = downloader._baixar_mp4_universal("https://www.youtube.com/watch?v=abc", pasta)
                self.assertIsNotNone(res)
                self.assertTrue(res.exists())
                self.assertEqual(
                    tentativas,
                    [
                        (False, None),
                        (True, None),
                        (True, ["mweb", "tv_simply"]),
                    ],
                )

    def test_mp4_fallback_nao_youtube_sem_player_client(self):
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            cookies_fake = Path(tmp) / "cookies.txt"
            cookies_fake.write_text("# Netscape HTTP Cookie File\n", encoding="utf-8")

            tentativas = []
            with mock.patch("downloader._opcoes_cookies", return_value={"cookiefile": str(cookies_fake)}), \
                 mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._inspecionar_codecs", return_value=("h264", "aac", 720)), \
                 mock.patch("downloader.subprocess.run") as mock_run:

                def ydl_factory(opts):
                    tentativas.append(("cookiefile" in opts, "extractor_args" in opts))
                    inst = mock.MagicMock()
                    if len(tentativas) == 1:
                        inst.__enter__.return_value.extract_info.side_effect = yt_dlp.utils.DownloadError(
                            "Sign in to confirm"
                        )
                    else:
                        def ok_extract(url, download=True):
                            raw_path = Path(opts["outtmpl"].replace("%(ext)s", "mp4"))
                            raw_path.write_bytes(b"video")
                            return {"title": "Reel Teste"}

                        inst.__enter__.return_value.extract_info.side_effect = ok_extract
                    return inst

                mock_ydl.side_effect = ydl_factory
                mock_run.side_effect = lambda cmd, **kw: (Path(cmd[-1]).write_bytes(b"remux"), mock.Mock(returncode=0))[1]

                res = downloader._baixar_mp4_universal("https://www.instagram.com/reel/xyz/", pasta)
                self.assertIsNotNone(res)
                self.assertEqual(tentativas, [(False, False), (True, False)])

    def test_mp4_nao_renomeia_non_mp4_quando_ffmpeg_falha(self):
        with tempfile.TemporaryDirectory() as tmp:
            pasta = Path(tmp) / "out"
            with mock.patch("downloader._opcoes_cookies", return_value={}), \
                 mock.patch("downloader.yt_dlp.YoutubeDL") as mock_ydl, \
                 mock.patch("downloader._inspecionar_codecs", return_value=("vp9", "opus", 720)), \
                 mock.patch("downloader.subprocess.run", return_value=mock.Mock(returncode=1)):

                def fake_extract(url, download=True):
                    outtmpl = mock_ydl.call_args.args[0]["outtmpl"]
                    raw_path = Path(outtmpl.replace("%(ext)s", "webm"))
                    raw_path.write_bytes(b"fakewebm")
                    return {"title": "Video WebM"}

                mock_ydl.return_value.__enter__.return_value.extract_info.side_effect = fake_extract
                res = downloader._baixar_mp4_universal("https://www.youtube.com/watch?v=abc", pasta)
                self.assertIsNotNone(res)
                self.assertTrue(res.exists())
                self.assertEqual(res.suffix, ".webm")


class TestQueueManager(unittest.TestCase):
    def test_concorrencia_e_retry(self):
        ativos = 0
        pico = 0
        lock = threading.Lock()
        concluidos = threading.Event()
        total_esperado = 4
        feitos = 0

        def fake_processar(
            url, pasta, cliente, formato, fallback_direct_audio=True, on_progress=None, cancel_event=None
        ):
            nonlocal ativos, pico, feitos
            with lock:
                ativos += 1
                pico = max(pico, ativos)
            time.sleep(0.05)
            with lock:
                ativos -= 1
                feitos += 1
                if feitos == total_esperado:
                    concluidos.set()
            p = Path(pasta) / f"{url.split('=')[-1]}.mp3"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(b"ok")
            return p

        with tempfile.TemporaryDirectory() as tmp, \
             mock.patch("downloader.processar_link", side_effect=fake_processar):
            q = queue_manager.DownloadQueue(max_workers=2)
            for i in range(total_esperado):
                q.enqueue(f"https://youtube.com/watch?v={i}", tmp, "Cliente", "MP3")
            self.assertTrue(concluidos.wait(timeout=5))
            self.assertLessEqual(pico, 2)
            q.shutdown(wait=True)

    def test_pausa_prioridade_cancelar_e_excluir(self):
        ordem_execucao = []
        concluidos = threading.Event()

        def fake_processar(
            url, pasta, cliente, formato, fallback_direct_audio=True, on_progress=None, cancel_event=None
        ):
            ordem_execucao.append(url)
            if len(ordem_execucao) == 2:
                concluidos.set()
            p = Path(pasta) / f"{url.split('=')[-1]}.mp3"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(b"ok")
            return p

        with tempfile.TemporaryDirectory() as tmp, \
             mock.patch("downloader.processar_link", side_effect=fake_processar):
            q = queue_manager.DownloadQueue(max_workers=1)
            q.pause_queue()
            a = q.enqueue("https://youtube.com/watch?v=A", tmp, "C", "MP3")
            b = q.enqueue("https://youtube.com/watch?v=B", tmp, "C", "MP3")
            c = q.enqueue("https://youtube.com/watch?v=C", tmp, "C", "MP3")
            d = q.enqueue("https://youtube.com/watch?v=D", tmp, "C", "MP3")

            self.assertTrue(q.move_top(c.id))
            self.assertTrue(q.pause_item(b.id))
            self.assertTrue(q.cancel_item(d.id))
            self.assertEqual(q.get_item(d.id).status, "CANCELADO")
            self.assertTrue(q.delete_item(d.id))
            self.assertIsNone(q.get_item(d.id))

            q.resume_queue()
            self.assertTrue(concluidos.wait(timeout=5))
            self.assertEqual(ordem_execucao, [c.url, a.url])
            self.assertEqual(q.get_item(b.id).status, "PAUSADO")
            self.assertTrue(q.resume_item(b.id))
            time.sleep(0.15)
            self.assertEqual(q.get_item(b.id).status, "CONCLUÍDO")
            q.shutdown(wait=True)


if __name__ == "__main__":
    unittest.main()
