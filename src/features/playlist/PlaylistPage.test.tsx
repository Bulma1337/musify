import { fireEvent, screen, waitFor } from "@testing-library/react";
import { fakePlaylists, fakeTracks } from "@/test/fakeProvider";
import { renderPage } from "@/test/renderPage";
import { PlaylistPage } from "./PlaylistPage";

const render = () => renderPage(<PlaylistPage />, { path: "/playlist/:id", url: "/playlist/pl1" });

describe("PlaylistPage", () => {
  it("shows the playlist and its tracks", async () => {
    render();
    expect(await screen.findByRole("heading", { name: "Road Trip" })).toBeInTheDocument();
    expect(screen.getByText("Private playlist")).toBeInTheDocument();
    expect(screen.getByText("Songs for the highway")).toBeInTheDocument();
    expect(await screen.findByText("Song 1")).toBeInTheDocument();
    expect(screen.getByText("Song 9")).toBeInTheDocument();
  });

  it("filters tracks inside the playlist", async () => {
    render();
    await screen.findByText("Song 1");
    fireEvent.change(screen.getByLabelText("Filter within playlist"), { target: { value: "Song 9" } });
    expect(screen.queryByText("Song 1")).not.toBeInTheDocument();
    expect(screen.getByText("Song 9")).toBeInTheDocument();
  });

  it("saves edited details through the provider", async () => {
    const { provider } = render();
    await screen.findByRole("heading", { name: "Road Trip" });
    fireEvent.click(screen.getAllByRole("button", { name: "Edit details" })[0]!);
    const name = await screen.findByLabelText("Name");
    fireEvent.change(name, { target: { value: "Night Trip" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(provider.calls).toContainEqual({
        method: "updatePlaylist",
        args: ["pl1", { name: "Night Trip", comment: "Songs for the highway" }],
      }),
    );
  });

  it("removes a track from the playlist via the context menu", async () => {
    const { provider } = render();
    const row = await screen.findByText("Song 7");
    fireEvent.contextMenu(row);
    fireEvent.click(await screen.findByText("Remove from this playlist"));
    await waitFor(() =>
      expect(provider.calls).toContainEqual({ method: "removeFromPlaylist", args: ["pl1", [2]] }),
    );
  });

  /** Makes the fake server keep its own list, so later positions count from what was removed. */
  function statefulServer(provider: ReturnType<typeof render>["provider"]) {
    const server = { tracks: [...fakePlaylists[0]!.tracks] };
    provider.getPlaylist = async () => ({ ...fakePlaylists[0]!, tracks: [...server.tracks] });
    provider.removeFromPlaylist = async (_id, indices) => {
      server.tracks = server.tracks.filter((_, i) => !indices.includes(i));
    };
    return server;
  }

  async function removeRow(title: string) {
    fireEvent.contextMenu(screen.getByText(title));
    fireEvent.click(await screen.findByText("Remove from this playlist"));
    await waitFor(() => expect(screen.queryByText(title)).not.toBeInTheDocument());
  }

  it("removes the chosen rows when one removal follows another", async () => {
    const { provider } = render();
    await screen.findByText("Song 1");
    const server = statefulServer(provider);
    await removeRow("Song 5");
    await removeRow("Song 7");
    await waitFor(() => expect(server.tracks.map((t) => t.id)).toEqual(["t1", "t9"]));
  });

  it("writes nothing when the playlist changed on the server", async () => {
    const { provider } = render();
    await screen.findByText("Song 1");
    const server = statefulServer(provider);
    server.tracks.unshift(fakeTracks[1]!);
    fireEvent.contextMenu(screen.getByText("Song 7"));
    fireEvent.click(await screen.findByText("Remove from this playlist"));
    // The refused removal reloads the list: the row added elsewhere shows up, nothing is gone.
    expect(await screen.findByText("Song 2")).toBeInTheDocument();
    expect(screen.getByText("Song 7")).toBeInTheDocument();
    expect(server.tracks.map((t) => t.id)).toEqual(["t2", "t1", "t5", "t7", "t9"]);
  });
});
