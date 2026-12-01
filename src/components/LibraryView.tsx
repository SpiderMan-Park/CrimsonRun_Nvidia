import { Play, Plus } from "./icons";
import { For, Show } from "solid-js";
import { generatedArt } from "../lib/art";
import { timeAgo } from "../lib/format";
import { launch, openContextMenu, query, select, setDialog, store, visibleGames } from "../lib/store";
import { GameCover } from "./GameArt";
import { BrandMark } from "./BrandMark";
import { Button } from "./ui/Button";
import { translate } from "../lib/i18n";

export function LibraryView() {

  return (
    <Show when={store.games.length > 0} fallback={<EmptyLibrary />}>
      <div class="library page-enter">
        <header class="library-header">
          <div>
            <h1 class="library-title">{translate("Library")}</h1>
            <p class="library-subtitle">
              {store.games.length} {store.games.length === 1 ? "game" : "games"}
            </p>
          </div>
          <Button variant="primary" icon={<Plus />} onClick={() => setDialog({ type: "add" })}>
            {translate("Add game")}
          </Button>
        </header>

        <Show
          when={visibleGames().length > 0}
          fallback={
            <p class="library-no-results">
              {query() ? translate('No games match "{query}".', { query: query() }) : translate("No games in this view.")}
            </p>
          }
        >
          <div class="library-grid">
            <For each={visibleGames()}>
              {(game, index) => (
                <article
                  onContextMenu={(e) => openContextMenu(game.id, e)}
                  class="library-card"
                  style={{ "--stagger": `${Math.min(index(), 12) * 24}ms` }}
                  data-running={store.running[game.id] ? "" : undefined}
                >
                  <button type="button" class="library-card-open" onClick={() => select(game.id)} aria-label={translate("Open {game}", { game: game.name })}>
                    <GameCover game={game} />
                  </button>
                  <button
                    type="button"
                    class="library-card-play"
                    aria-label={translate("Play {game}", { game: game.name })}
                    disabled={!!store.running[game.id] || store.launching[game.id]}
                    onClick={() => void launch(game.id)}
                  >
                    <Play />
                  </button>
                  <div class="library-card-meta">
                    {/* Generated covers already carry the name. */}
                    <Show when={game.artwork.cover}>
                      <span class="library-card-name">{game.name}</span>
                    </Show>
                    <span class="library-card-detail">
                      <Show
                        when={store.running[game.id]}
                        fallback={game.lastPlayed ? translate("Played {time}", { time: timeAgo(game.lastPlayed) }) : translate("Never played")}
                      >
                        <span class="running-label">{translate("Playing now")}</span>
                      </Show>
                    </span>
                  </div>
                </article>
              )}
            </For>
          </div>
        </Show>
      </div>
    </Show>
  );
}

/** First run: a fan of covers previews the library this screen is waiting for. */
function EmptyLibrary() {
  return (
    <div class="onboard">
      <div class="onboard-fan" aria-hidden="true">
        <div class="onboard-cover onboard-cover-left" style={{ background: generatedArt("CrimsonRun left") }} />
        <div class="onboard-cover onboard-cover-right" style={{ background: generatedArt("CrimsonRun right") }} />
        <div class="onboard-cover onboard-cover-center" style={{ background: generatedArt("CrimsonRun") }}>
          <BrandMark />
        </div>
      </div>

      <h1 class="onboard-title">{translate("Build your library")}</h1>
      <p class="onboard-text">
        {translate("Point CrimsonRun at any game folder. It finds the game, checks every file and keeps your saves safe.")}
      </p>

      <Button variant="primary" size="lg" icon={<Plus />} onClick={() => setDialog({ type: "add" })} data-autofocus>
        {translate("Add a game")}
      </Button>
      <p class="onboard-hint">
        <kbd>Ctrl</kbd>
        <kbd>N</kbd>
        <span>{translate("or drop a folder anywhere")}</span>
      </p>
    </div>
  );
}
