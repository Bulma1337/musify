import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import "@/i18n";
import { detectServer, factoryFor } from "@/api/registry";
import { ConnectServer } from "./ConnectServer";

vi.mock("@/api/registry", () => ({ detectServer: vi.fn(), factoryFor: vi.fn() }));

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("ConnectServer", () => {
  it("never sends the password to an address that was typed before", async () => {
    vi.mocked(detectServer).mockImplementation(async (input) => ({ kind: "subsonic", url: input.trim() }));
    const login = vi.fn().mockRejectedValue(new Error("stop here"));
    vi.mocked(factoryFor).mockReturnValue({ login } as never);
    render(<ConnectServer />);

    type("Server address", "https://a.example.com");
    type("Password", "secret");
    await screen.findByText(/^Found /, undefined, { timeout: 3000 });

    type("Server address", "https://b.example.com");
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));

    await waitFor(() => expect(login).toHaveBeenCalled());
    expect(login.mock.calls[0]![0]).toMatchObject({ url: "https://b.example.com" });
    expect(login).toHaveBeenCalledTimes(1);
  });
});
