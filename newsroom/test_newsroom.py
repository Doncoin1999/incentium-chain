"""Tests for the newsroom: cd newsroom && python3 -m unittest test_newsroom"""
import json
import os
import shutil
import sys
import tempfile
import threading
import time
import unittest
import urllib.request
from http.server import ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import newsroom as nr  # noqa: E402


def item(**kw):
    d = {"title": "Quantum-safe accounts", "summary": "Runtime 20 adds them.", "body": "## What\n\nText **bold**.",
         "publish_at": int(time.time()) + 3600}
    d.update(kw)
    return d


class NewsroomTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.web = os.path.join(self.tmp, "web")
        os.makedirs(os.path.join(self.web, "news"))
        shutil.copy(os.path.join(HERE, "..", "site", "news", "index.html"), os.path.join(self.web, "news", "index.html"))
        with open(os.path.join(self.web, "news", "news.json"), "w") as f:
            json.dump([{"date": "2026-12-01", "kind": "world", "title": "Old", "summary": "old", "url": "https://x.org/a"}], f)
        self.room = nr.Newsroom(os.path.join(self.tmp, "data"), self.web)

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def news(self):
        return json.load(open(os.path.join(self.web, "news", "news.json")))

    def test_scheduled_story_waits_then_publishes_with_its_page(self):
        it = self.room.create(item())
        self.assertEqual(it["status"], "scheduled")
        self.assertEqual(len(self.news()), 1)
        self.assertEqual(self.room.publish_due(now=it["publish_at"] + 1), 1)
        news = self.news()
        self.assertEqual(news[0]["title"], "Quantum-safe accounts")
        self.assertEqual(news[0]["url"], "https://incentium.org/news/quantum-safe-accounts/")
        self.assertEqual(news[1]["title"], "Old")  # older items stay
        page = open(os.path.join(self.web, "news", "quantum-safe-accounts", "index.html")).read()
        self.assertIn("<h2>What</h2>", page)
        self.assertIn("<b>bold</b>", page)
        self.assertIn("ic:topbar", page)
        self.assertIn("<title>Quantum-safe accounts · News · Incentium</title>", page)

    def test_many_stories_go_out_in_time_order(self):
        now = int(time.time())
        for k in range(12):
            self.room.create(item(title=f"Story {k}", publish_at=now + 3600 * (k + 1)))
        self.assertEqual(self.room.publish_due(now=now + 3600 * 3 + 1), 3)
        self.assertEqual(sum(1 for i in self.room.items() if i["status"] == "scheduled"), 9)
        self.assertEqual([n["title"] for n in self.news()][:3], ["Story 2", "Story 1", "Story 0"])

    def test_due_now_publishes_at_once_and_link_only_story(self):
        it = self.room.create(item(title="Elsewhere", body="", url="https://example.org/story", publish_at=int(time.time()) - 5))
        self.assertEqual(self.room.get(it["id"])["status"], "published")
        self.assertEqual(self.news()[0]["url"], "https://example.org/story")
        self.assertFalse(os.path.exists(os.path.join(self.web, "news", "elsewhere")))

    def test_edit_unpublish_and_delete(self):
        it = self.room.create(item(publish_at=int(time.time()) - 1))
        self.room.update(it["id"], item(title="Quantum-safe accounts", summary="New summary", publish_at=it["publish_at"]))
        self.assertEqual(self.news()[0]["summary"], "New summary")
        self.room.unpublish(it["id"])
        self.assertEqual(self.room.get(it["id"])["status"], "draft")
        self.assertEqual([n["title"] for n in self.news()], ["Old"])
        self.assertFalse(os.path.exists(os.path.join(self.web, "news", "quantum-safe-accounts")))
        self.room.delete(it["id"])
        self.assertIsNone(self.room.get(it["id"]))

    def test_drafts_are_never_published(self):
        it = self.room.create(item(draft=True, publish_at=int(time.time()) - 100))
        self.assertEqual(self.room.publish_due(), 0)
        self.assertEqual(self.room.get(it["id"])["status"], "draft")

    def test_a_folder_it_did_not_make_is_never_used_or_deleted(self):
        os.makedirs(os.path.join(self.web, "news", "quantum-safe-accounts"))
        it = self.room.create(item())
        self.assertEqual(it["slug"], "quantum-safe-accounts-2")

    def test_validation(self):
        for bad in (item(title=""), item(summary=""), item(summary="x" * 701), item(body="", url=""),
                    item(url="javascript:alert(1)"), item(publish_at=0)):
            with self.assertRaises(ValueError):
                self.room.create(bad)

    def test_markup_is_escaped_and_links_are_checked(self):
        out = nr.render_body('<script>alert(1)</script>\n\n[x](javascript:alert(1)) [ok](https://a.org/b)\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |')
        self.assertNotIn("<script>", out)
        self.assertNotIn('href="javascript', out)
        self.assertIn('<a href="https://a.org/b" rel="noopener">ok</a>', out)
        self.assertIn("<ul><li>one</li><li>two</li></ul>", out)
        self.assertIn("<th>a</th>", out)
        self.assertIn("<td>2</td>", out)


class HttpTest(unittest.TestCase):
    def setUp(self):
        self.t = NewsroomTest("test_validation"); self.t.setUp()
        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), nr.make_handler(self.t.room))
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.base = f"http://127.0.0.1:{self.srv.server_address[1]}"

    def tearDown(self):
        self.srv.shutdown(); self.t.tearDown()

    def req(self, path, body=None, headers=None):
        r = urllib.request.Request(self.base + path, data=None if body is None else json.dumps(body).encode(), headers=headers or {})
        try:
            with urllib.request.urlopen(r) as resp:
                return resp.status, resp.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    def test_only_caddy_checked_admins_and_only_our_page_can_write(self):
        admin = {"X-Incentium-User": "jan@incentium.org"}
        self.assertEqual(self.req("/adm/")[0], 403)
        code, page = self.req("/adm/", headers=admin)
        self.assertEqual(code, 200); self.assertIn("jan@incentium.org", page)
        self.assertEqual(self.req("/adm/api/items", item(), admin)[0], 403)  # no Origin / X-Newsroom
        hdr = dict(admin, **{"Origin": "https://incentium.org", "X-Newsroom": "1", "Content-Type": "application/json"})
        code, out = self.req("/adm/api/items", item(), hdr)
        self.assertEqual(code, 200, out)
        nid = json.loads(out)["id"]
        code, out = self.req("/adm/api/items", headers=admin)
        self.assertEqual(json.loads(out)["items"][0]["id"], nid)
        self.assertEqual(self.req(f"/adm/api/items/{nid}/publish-now", {}, hdr)[0], 200)
        self.assertEqual(json.loads(self.req("/adm/api/items", headers=admin)[1])["items"][0]["status"], "published")
        code, out = self.req("/adm/api/items", item(title=""), hdr)
        self.assertEqual(code, 400); self.assertIn("title", json.loads(out)["error"])


if __name__ == "__main__":
    unittest.main()
