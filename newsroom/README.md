# Incentium newsroom (incentium.org/adm/)

Write news for incentium.org/news/, paste or type the text, and publish it now or at a time you
choose. Any number of stories can wait in the queue; the service publishes each one within 20
seconds of its time. Only Incentium admins (the admin accounts of auth.incentium.org) get in.

Install on the server that serves incentium.org:

    cd ~/incentium-chain && git pull && bash newsroom/deploy/install-newsroom.sh

Then open https://incentium.org/adm/ and sign in. After the first visit, an **Adm** tab shows in
the site's top bar on that browser.

From the command line: `python3 newsroom/newsroom.py list` and `python3 newsroom/newsroom.py publish-due`.
Stories are kept in `~/incentium-newsroom/items.json`; published ones are also written to the web
folder (`news/news.json` and `news/<slug>/index.html`). `site/deploy/news.py` still works for
quick link-only items.

Tests: `cd newsroom && python3 -m unittest test_newsroom`.
