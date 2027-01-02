// SPDX-License-Identifier: AGPL-3.0-only
// The screens of the market (task 2.56, ADR 0182): looking and buying first,
// then selling. What they do: buy.js, sell.js, files.js.
const back = '<button class="back" data-back aria-label="Back">‹</button>';

const buying = `
  <section class="screen" data-screen="market">
    <h2>Market</h2>
    <p>What people make, no longer need or can do for you.</p>
    <p class="card" id="market-closed" hidden>Buying and selling open later. Look around, and get your own things ready if you like.</p>
    <form class="find" id="market-find" role="search">
      <input class="field small" id="market-words" type="search" maxlength="80" enterkeyhint="search" aria-label="What are you looking for?" placeholder="e.g. bicycle">
      <button class="btn small" type="submit">Search</button>
    </form>
    <div class="chips" id="market-kinds" role="group" aria-label="Kinds of offers"></div>
    <button class="btn primary" data-go="sell">Sell or give something</button>
    <h3 class="section" id="market-title">New on the shelf</h3>
    <p class="fine" id="market-demo" hidden>These are examples: you are in the demo.</p>
    <p class="fine" id="market-note" role="status"></p>
    <ul class="list pick offers" id="market-new"></ul>
    <button class="btn" id="market-all" hidden>Show all</button>
    <ul class="list pick" data-rows="market" hidden></ul>
  </section>

  <section class="screen" data-screen="search">
    ${back}
    <h2>Search</h2>
    <form class="find" id="search-find" role="search">
      <input class="field small" id="search-words" type="search" maxlength="80" enterkeyhint="search" aria-label="What are you looking for?" placeholder="e.g. bicycle">
      <button class="btn small" type="submit">Search</button>
    </form>
    <p class="fine">Your phone searches by itself. Nobody learns what you look for.</p>
    <details class="more" id="search-more">
      <summary>Narrow it down</summary>
      <div class="fields">
        <label class="label" for="search-kind">Kind</label>
        <select class="field small" id="search-kind"></select>
        <label class="label" for="search-category">Category</label>
        <select class="field small" id="search-category"></select>
        <label class="label" for="search-country">Can be had in</label>
        <select class="field small" id="search-country"></select>
        <label class="label" for="search-near">To pick up near (town or postcode)</label>
        <input class="field small" id="search-near" type="text" maxlength="60" autocomplete="off">
        <label class="label" for="search-max">At most, in {units}</label>
        <input class="field small" id="search-max" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
        <label class="label" for="search-sort">Order</label>
        <select class="field small" id="search-sort"></select>
      </div>
    </details>
    <div class="card" id="search-seller" hidden>
      <p>Only what one seller offers.</p>
      <button class="btn small" id="search-everybody">Show everybody’s</button>
    </div>
    <p class="sub" id="search-count" role="status"></p>
    <ul class="list pick offers" id="search-list"></ul>
    <button class="btn" id="search-next" hidden>Show more</button>
  </section>

  <section class="screen" data-screen="offer">
    ${back}
    <h2 id="offer-title"></h2>
    <div class="photos" id="offer-photos"></div>
    <div class="amount mid" id="offer-price"></div>
    <p class="fine" id="offer-local"></p>
    <p class="fine" id="offer-had" hidden></p>
    <p class="sub" id="offer-line"></p>
    <p class="long" id="offer-text"></p>
    <div id="offer-sample" hidden>
      <button class="btn" id="offer-listen">Free sample</button>
      <p class="fine" id="offer-sample-note" role="status"></p>
      <div id="offer-shown"></div>
    </div>
    <div id="offer-parts" hidden>
      <h3 class="section" id="offer-parts-title"></h3>
      <ul class="list pick offers" id="offer-parts-list"></ul>
    </div>
    <h3 class="section">How you get it</h3>
    <ul class="list" id="offer-ways"></ul>
    <h3 class="section">Who sells it</h3>
    <p id="offer-who"></p>
    <div class="row">
      <button class="btn small" id="offer-more">All offers of this seller</button>
      <button class="btn small" id="offer-hide">Hide this seller</button>
    </div>
    <details class="dots" id="offer-menu" hidden><summary aria-label="More">…</summary><div><button class="btn small" id="offer-report" data-lock="report">Report</button></div></details>
    <p class="fine" id="offer-reported" hidden>You reported this. It is hidden on this phone.</p>
    <div class="grow"></div>
    <p class="fine" id="offer-note" role="status"></p>
    <button class="btn primary" id="offer-buy" data-lock="closed">Buy</button>
  </section>

  <section class="screen" data-screen="buy">
    ${back}
    <h2>Buy</h2>
    <p class="who" id="buy-title"></p>
    <form class="fields" id="buy-form">
      <div id="buy-ways-box">
        <label class="label" for="buy-way">How you get it</label>
        <select class="field small" id="buy-way"></select>
      </div>
      <div id="buy-post" hidden>
        <label class="label" for="buy-country">Send it to</label>
        <select class="field small" id="buy-country"></select>
        <label class="label" for="buy-address">Name and address on the parcel</label>
        <textarea class="field small" id="buy-address" rows="4" maxlength="500" autocomplete="street-address"></textarea>
        <p class="fine">It may be a friend’s. Only the seller can read it, and only once you have bought.</p>
      </div>
      <label class="label" for="buy-word">A word to the seller (if you like)</label>
      <textarea class="field small" id="buy-word" rows="2" maxlength="500"></textarea>
      <ul class="list sums" id="buy-sums"></ul>
      <p class="fine" id="buy-cash" hidden></p>
      <p>Your {units} stay in your account, held, until you have it. Only then the seller gets them.</p>
      <p class="fine" id="buy-until"></p>
      <p class="fine" id="buy-note" role="status"></p>
      <button class="btn primary" id="buy-go" type="submit" data-lock="closed">Buy</button>
    </form>
  </section>

  <section class="screen" data-screen="orders">
    ${back}
    <h2>What you bought</h2>
    <p class="sub" id="orders-note" role="status"></p>
    <ul class="list pick offers" id="orders-list"></ul>
  </section>

  <section class="screen" data-screen="order">
    ${back}
    <h2 id="order-title"></h2>
    <div class="amount big"><span id="order-amount"></span><small>{units}</small></div>
    <p id="order-state" role="status"></p>
    <p class="fine" id="order-more"></p>
    <div class="card" id="order-address-card" hidden>
      <p class="label" id="order-address-label"></p>
      <p class="long" id="order-address"></p>
    </div>
    <div class="card" id="order-word-card" hidden>
      <p class="label">A word from the buyer</p>
      <p class="long" id="order-word"></p>
    </div>
    <div class="card" id="order-off-card" hidden>
      <p>It still stands on your shelf. If you had only one, take it down, so that nobody buys it a second time.</p>
      <button class="btn small" id="order-off">Take it down</button>
    </div>
    <button class="btn" id="order-open" hidden>Open it in your library</button>
    <ul class="notes" id="order-answers"></ul>
    <button class="btn" id="order-case" hidden></button>
    <div class="fields" id="order-say" hidden>
      <label class="label" for="order-text" id="order-text-label"></label>
      <textarea class="field small" id="order-text" rows="2" maxlength="500"></textarea>
      <button class="btn small" id="order-reply">Send only these words</button>
    </div>
    <div class="grow"></div>
    <p class="fine" id="order-note" role="status"></p>
    <button class="btn primary" id="order-main" hidden></button>
    <button class="btn" id="order-other" hidden></button>
  </section>

  <section class="screen" data-screen="library">
    ${back}
    <h2>Your library</h2>
    <p>The files you bought. What is on this phone opens without a network, too.</p>
    <p class="fine" id="library-demo" hidden>These are examples: you are in the demo.</p>
    <p class="sub" id="library-note" role="status"></p>
    <ul class="list pick offers" id="library-works"></ul>
    <p class="fine" id="library-fetch" hidden>What is not on this phone yet is fetched when you open it. Do it soon: the market keeps a file only as long as its seller offers it.</p>
    <div id="library-tickets-box" hidden>
      <h3 class="section">Listening tickets</h3>
      <ul class="list pick offers" id="library-tickets"></ul>
    </div>
    <p class="card" id="library-elsewhere" hidden></p>
    <button class="link" id="library-reported" data-go="reports" hidden></button>
    <div class="grow"></div>
    <button class="btn" data-go="bring">Bought on another phone</button>
    <button class="btn" data-go="orders">What you bought</button>
    <button class="link" data-go="passing">Pass files on to others</button>
  </section>

  <section class="screen" data-screen="bring">
    ${back}
    <h2>Two phones, one library</h2>
    <p>What opens a file you bought lies on the phone that bought it, and nowhere else. This is how your other phone gets it, too.</p>
    <p class="fine" id="bring-demo" hidden>In the demo there is only this one phone.</p>
    <div class="card" id="bring-give" hidden>
      <p class="label" id="bring-give-what"></p>
      <p>Say yes only if you hold the other phone in your hand. It can then open them as well, and this phone keeps them.</p>
      <button class="btn primary" id="bring-give-yes">Yes, hand them over</button>
      <button class="link" id="bring-give-no">Not now</button>
    </div>
    <div class="card" id="bring-both">
      <p class="label">You have both phones</p>
      <p>The phone that is to get the files shows a code, the other one scans it.</p>
      <div class="qr" id="bring-qr" role="img" aria-label="Code for your other phone" hidden></div>
      <p class="fine" id="bring-note" role="status"></p>
      <button class="btn primary" id="bring-show">This phone gets them</button>
      <button class="btn" id="bring-scan">This phone gives them</button>
    </div>
    <div class="card" id="bring-gone">
      <p class="label">The other phone is gone</p>
      <p>This phone can ask the sellers for the keys once more. Their phones answer by themselves when they next look into the market.</p>
      <p class="fine" id="bring-lost" role="status"></p>
      <button class="btn" id="bring-ask" hidden>Ask the sellers</button>
    </div>
    <div class="card">
      <p class="label">What does not come back without the old phone</p>
      <ul>
        <li>Files bought long ago: about a month after a purchase is settled, nobody can prove it any more.</li>
        <li>Files whose seller has left, or which the market no longer keeps.</li>
        <li>Listening tickets, and words or links a seller sent you.</li>
      </ul>
      <p>So save a copy of what matters to you.</p>
    </div>
  </section>

  <section class="screen" data-screen="passing">
    ${back}
    <h2>Pass files on to others</h2>
    <p>Many people often want the same song at the same time. If your phone passes on what it has loaded, the market needs fewer computers, and everybody gets it sooner.</p>
    <label class="choice" id="passing-box" data-lock="closed"><input type="checkbox" id="passing-on"><span>Pass files on from this phone</span></label>
    <p class="fine" id="passing-note">This opens later. Until then nothing is passed on.</p>
    <div class="card">
      <p class="label">What it would do</p>
      <ul>
        <li>Only on Wi-Fi and only while the phone is charging.</li>
        <li>Only locked files and free samples, never something you have opened. Without a key nobody can use a locked file, and a key is never passed on.</li>
        <li>Whoever loads from you can see the internet address of your phone, and that it has this file. Not your name.</li>
        <li>Off again at any time, from that moment on.</li>
      </ul>
    </div>
  </section>

  <section class="screen" data-screen="viewer">
    ${back}
    <h2 id="viewer-title"></h2>
    <p class="sub" id="viewer-part"></p>
    <p class="fine" id="viewer-note" role="status"></p>
    <progress id="viewer-load" max="1" value="0" aria-label="How much of it is here" hidden></progress>
    <button class="btn" id="viewer-again" hidden>Try again</button>
    <div class="shown" id="viewer-shown"></div>
    <button class="btn small" id="viewer-larger" hidden></button>
    <p class="fine" id="viewer-hosts" hidden></p>
    <details class="dots" id="viewer-menu" hidden><summary aria-label="More">…</summary><div><button class="btn small" id="viewer-report" data-lock="report">Report</button></div></details>
    <div class="grow"></div>
    <div class="row" id="viewer-do" hidden>
      <button class="btn small" id="viewer-save">Save a copy</button>
      <button class="btn small" id="viewer-off">Take it off this phone</button>
    </div>
  </section>

  <section class="screen" data-screen="player">
    ${back}
    <h2 id="player-title"></h2>
    <p class="sub" id="player-part"></p>
    <progress id="player-load" max="1" value="0" aria-label="How much of it is here" hidden></progress>
    <div id="player-box" hidden>
      <input type="range" id="player-at" min="0" max="1" step="1" value="0" aria-label="Where you are in it">
      <div class="times" aria-hidden="true"><span id="player-now">0:00</span><span id="player-all">0:00</span></div>
      <div class="playing">
        <button class="btn small" id="player-back" aria-label="15 seconds back">−15</button>
        <button class="btn primary" id="player-go">Play</button>
        <button class="btn small" id="player-on" aria-label="30 seconds on">+30</button>
      </div>
      <label class="label" for="player-rate">Speed</label>
      <select class="field small" id="player-rate"></select>
    </div>
    <p class="fine" id="player-note" role="status"></p>
    <button class="btn" id="player-again" hidden>Try again</button>
    <button class="btn" id="player-next" hidden></button>
    <button class="btn" id="player-keep" data-lock="closed" hidden>Keep this song</button>
    <div id="player-chapters-box" hidden>
      <h3 class="section">Chapters</h3>
      <ul class="list pick" id="player-chapters"></ul>
    </div>
    <div class="grow"></div>
    <div class="row" id="player-do" hidden>
      <button class="btn small" id="player-save">Save a copy</button>
      <button class="btn small" id="player-off">Take it off this phone</button>
    </div>
    <details class="dots" id="player-menu" hidden><summary aria-label="More">…</summary><div><button class="btn small" id="player-report" data-lock="report">Report</button></div></details>
  </section>

  <section class="screen" data-screen="ticket">
    ${back}
    <h2 id="ticket-title"></h2>
    <p class="who" id="ticket-left"></p>
    <p class="fine" id="ticket-note" role="status"></p>
    <ul class="list pick offers" id="ticket-songs"></ul>
  </section>

  <section class="screen" data-screen="complaint">
    ${back}
    <h2>Something is wrong</h2>
    <p id="complaint-what"></p>
    <div class="fields">
      <div id="complaint-parts" hidden>
        <p class="label">Which ones?</p>
        <div id="complaint-works"></div>
      </div>
      <label class="label" for="complaint-text">What is wrong?</label>
      <textarea class="field small" id="complaint-text" rows="5" maxlength="2000"></textarea>
    </div>
    <p>Your {units} stay held. The seller can give them back at once. If you do not agree with each other, the team decides.</p>
    <p class="fine">Your words stay on this phone until somebody has to decide; the ledger only gets a mark that shows they were not changed.</p>
    <div class="grow"></div>
    <p class="fine" id="complaint-note" role="status"></p>
    <button class="btn primary" id="complaint-go">Hold the payment</button>
  </section>`;

const selling = `
  <section class="screen" data-screen="sell">
    ${back}
    <h2 id="sell-title">Sell or give something</h2>
    <div class="ways" id="sell-kinds">
      <button class="btn primary" data-go="quick">Things, with the camera</button>
      <p>The quickest way, for one thing or many: a photo of each, or its barcode.</p>
      <button class="btn" data-kind="thing">A thing</button>
      <p>Something you made or no longer need. Picked up, or by post.</p>
      <button class="btn" data-kind="gift">A thing to give away</button>
      <p>Free; who likes thanks you with {units}.</p>
      <button class="btn" data-go="upload">Files</button>
      <p>Songs, books, pictures, plans, films: sold as often as you like.</p>
      <button class="btn" data-kind="service">Something you do online</button>
      <p>Lessons, translations, design, advice.</p>
    </div>
    <form class="fields" id="sell-form" hidden>
      <!-- What the camera found goes in here and may be changed (quick.js, ADR 0187). -->
      <p class="fine" id="sell-turn" role="status" hidden></p>
      <div class="row" id="sell-gift" role="group" aria-label="Sell it or give it away?" hidden>
        <button class="btn" type="button" data-gift="">Sell it</button>
        <button class="btn" type="button" data-gift="1">Give it away</button>
      </div>
      <div class="photos" id="sell-photos"></div>
      <label class="btn file" id="sell-photo-button"><span id="sell-photo-word">Add a photo</span><input id="sell-photo" type="file" accept="image/*" multiple></label>
      <button class="btn small" id="sell-code" type="button" hidden>Read its barcode</button>
      <p class="fine" id="sell-photo-note" role="status"></p>
      <label class="label" for="sell-name">What is it?</label>
      <input class="field small" id="sell-name" type="text" maxlength="80" autocomplete="off">
      <div class="chips" id="sell-near" role="group" aria-label="Is it one of these?" hidden></div>
      <p class="fine" id="sell-source" hidden></p>
      <p class="fine" id="sell-food" hidden>Food: only your own, still closed. Write the date on it into the text.</p>
      <div id="sell-state-box" hidden>
        <p class="label" id="sell-state-label">How is it?</p>
        <div class="chips" id="sell-state" role="group" aria-labelledby="sell-state-label"></div>
      </div>
      <label class="label" for="sell-category">Category</label>
      <select class="field small" id="sell-category"></select>
      <label class="label" for="sell-price" id="sell-price-label"></label>
      <input class="field small" id="sell-price" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
      <div class="chips" id="sell-prices" role="group" aria-label="Usual prices" hidden></div>
      <details class="more" id="sell-advice">
        <summary>Not sure about the price?</summary>
        <label class="label" for="sell-local" id="sell-local-label">What would you ask in your own money?</label>
        <input class="field small" id="sell-local" type="text" inputmode="decimal" maxlength="14" autocomplete="off">
        <button class="btn small" id="sell-use" type="button" hidden></button>
        <p class="fine" id="sell-hint" role="status"></p>
      </details>
      <details class="more" id="sell-where">
        <summary id="sell-where-line">Where is it, and how does it get to the buyer?</summary>
        <label class="label" for="sell-country">Where is it?</label>
        <select class="field small" id="sell-country"></select>
        <div id="sell-way-box">
          <label class="label" for="sell-way">How does the buyer get it?</label>
          <select class="field small" id="sell-way"></select>
        </div>
        <div id="sell-place-box">
          <label class="label" for="sell-place">Postcode and town (everybody sees this)</label>
          <input class="field small" id="sell-place" type="text" maxlength="60" autocomplete="off">
        </div>
        <div id="sell-post-box" hidden>
          <label class="label" for="sell-cash" id="sell-cash-label"></label>
          <input class="field small" id="sell-cash" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
          <label class="label" for="sell-world" id="sell-world-label"></label>
          <input class="field small" id="sell-world" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
          <p class="fine" id="sell-fee"></p>
        </div>
      </details>
      <label class="label" for="sell-text" id="sell-text-label">Tell more (if you like)</label>
      <textarea class="field small" id="sell-text" rows="4" maxlength="4000"></textarea>
      <label class="choice"><input type="checkbox" id="sell-true"><span id="sell-true-word">It is mine to sell, I describe it truly, and it is nothing forbidden.</span></label>
      <p class="warn" id="sell-doubt" hidden></p>
      <p class="fine" id="sell-note" role="status"></p>
      <button class="btn primary" id="sell-go" type="submit"></button>
      <button class="btn" id="sell-keep" type="button">Keep it for later</button>
      <button class="link" id="sell-drop" type="button" hidden>Throw it away</button>
      <button class="link" id="sell-other" type="button">Something else instead</button>
    </form>
  </section>

  <section class="screen" data-screen="quick">
    ${back}
    <h2 id="quick-head">With the camera</h2>
    <p id="quick-how"></p>
    <div class="cam" id="quick-cam" hidden><video id="quick-video" playsinline muted aria-label="What the camera sees"></video></div>
    <p class="fine" id="quick-note" role="status"></p>
    <p id="quick-lost" role="status" hidden></p>
    <button class="btn primary" id="quick-shot" hidden>Take the photo</button>
    <button class="btn" id="quick-on" hidden></button>
    <label class="btn file" id="quick-pick-button"><span>Pick photos</span><input id="quick-pick" type="file" accept="image/*" multiple></label>
    <details class="more">
      <summary>Type the number instead</summary>
      <form class="find" id="quick-type">
        <input class="field small" id="quick-number" type="text" inputmode="numeric" maxlength="24" autocomplete="off" enterkeyhint="done" aria-label="The number under the stripes, or the ISBN of a book">
        <button class="btn small" type="submit">Use it</button>
      </form>
      <p class="fine">The number under the stripes, or the ISBN of a book.</p>
    </details>
    <h3 class="section" id="quick-title" hidden>Taken so far</h3>
    <ul class="list mine" id="quick-list"></ul>
    <p class="fine" id="quick-word"></p>
  </section>

  <section class="screen" data-screen="upload">
    ${back}
    <h2>Sell files</h2>
    <p>Pick as many as you like. Each is made ready on this phone, compared with other works, and locked until somebody buys it.</p>
    <p class="card" id="upload-state" hidden></p>
    <form class="fields" id="upload-form">
      <label class="btn primary file" id="upload-button"><span id="upload-word">Pick files</span><input id="upload-files" type="file" multiple></label>
      <p class="fine" id="upload-picked" role="status"></p>
      <div id="upload-all" hidden>
        <label class="label" for="upload-price">Price of each, in {units}</label>
        <input class="field small" id="upload-price" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
        <label class="choice" id="upload-step-box"><input type="checkbox" id="upload-step"><span id="upload-step-word"></span></label>
        <label class="label" for="upload-category">Category</label>
        <select class="field small" id="upload-category"></select>
        <label class="label" for="upload-label">Only a piece of something, or not finished?</label>
        <select class="field small" id="upload-label"></select>
        <label class="label" for="upload-age">For what age?</label>
        <select class="field small" id="upload-age"></select>
        <label class="label" for="upload-text">Tell more (if you like)</label>
        <textarea class="field small" id="upload-text" rows="3" maxlength="4000"></textarea>
        <label class="choice"><input type="checkbox" id="upload-sample" checked><span>With a free sample: 30 seconds, or a small picture</span></label>
        <label class="choice"><input type="checkbox" id="upload-true"><span>I made it or may sell it, I describe it truly, and it is nothing forbidden.</span></label>
        <button class="btn primary" id="upload-add" type="submit"></button>
      </div>
      <p class="fine" id="upload-note" role="status"></p>
    </form>
    <div id="upload-queue" hidden>
      <h3 class="section">On the way</h3>
      <ul class="list" id="upload-list"></ul>
      <label class="btn file" id="upload-again" hidden><span>Pick the missing files again</span><input id="upload-missing" type="file" multiple></label>
      <button class="btn primary" id="upload-run" data-lock="closed"></button>
      <p class="fine" id="upload-confirm"></p>
    </div>
  </section>

  <section class="screen" data-screen="shelf">
    ${back}
    <h2>Your shelf</h2>
    <p class="sub" id="shelf-note" role="status"></p>
    <div class="card" id="shelf-drafts" hidden>
      <p class="title" id="shelf-drafts-title"></p>
      <p id="shelf-drafts-text"></p>
      <ul class="list pick offers" id="shelf-drafts-list"></ul>
      <button class="btn" id="shelf-through" hidden>Go through them, one by one</button>
    <button class="btn primary" id="shelf-publish">Put all on the shelf</button>
    </div>
    <div class="card" id="shelf-until" hidden>
      <p id="shelf-until-text"></p>
      <button class="btn small" id="shelf-renew">Show my things longer</button>
    </div>
    <div class="card" id="shelf-waiting" hidden>
      <p class="title" id="shelf-waiting-title"></p>
      <p id="shelf-waiting-text"></p>
      <button class="btn" id="shelf-collect" hidden>Collect it now</button>
    </div>
    <ul class="list offers mine" id="shelf-list"></ul>
    <button class="btn primary" data-go="sell">Add something</button>
    <button class="btn" id="shelf-packages" data-go="packages" hidden>Packages and listening tickets</button>
  </section>

  <section class="screen" data-screen="sales">
    ${back}
    <h2>What you sold</h2>
    <p class="sub" id="sales-note" role="status"></p>
    <ul class="list pick offers" id="sales-list"></ul>
  </section>

  <section class="screen" data-screen="packages">
    ${back}
    <h2>Packages</h2>
    <p>Several of your files at one price, one payment. Each stays on sale alone as well.</p>
    <p class="sub" id="packages-note" role="status"></p>
    <div id="packages-ideas-box" hidden>
      <h3 class="section">These would go together</h3>
      <ul class="list pick" id="packages-ideas"></ul>
    </div>
    <form class="fields" id="packages-form" hidden>
      <h3 class="section">Your package</h3>
      <div class="ticks" id="packages-works" role="group" aria-label="Files in the package"></div>
      <label class="label" for="packages-title">Title</label>
      <input class="field small" id="packages-title" type="text" maxlength="80" autocomplete="off">
      <label class="label" for="packages-price">Price, in {units}</label>
      <input class="field small" id="packages-price" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
      <p class="fine" id="packages-alone" role="status"></p>
      <label class="choice"><input type="checkbox" id="packages-true"><span>I made it or may sell it, I describe it truly, and it is nothing forbidden.</span></label>
      <button class="btn primary" id="packages-go" type="submit">Put the package on the shelf</button>
    </form>
    <div id="tickets-box" hidden>
      <h3 class="section">Listening ticket</h3>
      <p>For a small price somebody hears all your songs for an hour, in lesser quality. Who likes one keeps it, and the ticket’s price comes off.</p>
      <p class="fine" id="tickets-songs"></p>
      <button class="btn" id="tickets-prepare" hidden>Make the copies for listening</button>
      <form class="fields" id="tickets-form" hidden>
        <label class="label" for="tickets-minutes">Minutes</label>
        <input class="field small" id="tickets-minutes" type="text" inputmode="numeric" maxlength="4" autocomplete="off">
        <label class="label" for="tickets-price">Price, in {units}</label>
        <input class="field small" id="tickets-price" type="text" inputmode="decimal" maxlength="12" autocomplete="off">
        <button class="btn" type="submit" id="tickets-go">Put the ticket on the shelf</button>
      </form>
      <p class="fine" id="tickets-note" role="status"></p>
    </div>
  </section>`;

export const html = buying + selling;
