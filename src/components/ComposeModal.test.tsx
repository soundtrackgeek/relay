// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api } from "../api/tauri";
import type { AccountWithStats, ComposeSeed, Draft } from "../types/relay";
import { ComposeModal } from "./ComposeModal";

vi.mock("../api/tauri", () => ({
  api: { saveDraft: vi.fn(), sendEmail: vi.fn() },
}));

const account = (id: string, provider: "gmail" | "yahoo") =>
  ({ id, provider, display_name: id, email: `${id}@example.com` }) as AccountWithStats;

const gmail = account("test-gmail", "gmail");
const yahoo = account("test-yahoo", "yahoo");
const seed: ComposeSeed = { accountId: yahoo.id, to: "to@example.com", body: "Hello" };

const onClose = vi.fn();
const modal = (accounts: AccountWithStats[]) => (
  <ComposeModal
    accounts={accounts}
    seed={seed}
    onClose={onClose}
    onSent={vi.fn()}
    onDraftSaved={vi.fn()}
  />
);

const from = () => screen.getByLabelText<HTMLSelectElement>("From");
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });

beforeEach(() => {
  vi.mocked(api.saveDraft).mockResolvedValue({ id: "draft-1" } as Draft);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

test("keeps a removed sender and blocks save/send until another is chosen", async () => {
  const { rerender } = render(modal([gmail, yahoo]));
  rerender(modal([gmail]));

  expect(from().value).toBe(yahoo.id);
  expect(from().selectedOptions[0].textContent).toContain(yahoo.email);
  expect(button("Save Draft").disabled).toBe(true);
  expect(button("Send").disabled).toBe(true);
  fireEvent.click(button("Save Draft"));
  fireEvent.click(button("Send"));
  expect(api.saveDraft).not.toHaveBeenCalled();
  expect(api.sendEmail).not.toHaveBeenCalled();

  fireEvent.change(from(), { target: { value: gmail.id } });
  expect(button("Send").disabled).toBe(false);
  fireEvent.click(button("Save Draft"));
  await waitFor(() =>
    expect(api.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ account_id: gmail.id })),
  );
});

test("treats a changed From as an unsaved change", () => {
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
  render(modal([gmail, yahoo]));

  fireEvent.change(from(), { target: { value: gmail.id } });
  fireEvent.click(button("Cancel"));
  expect(confirm).toHaveBeenCalledOnce();
  expect(onClose).not.toHaveBeenCalled();

  fireEvent.change(from(), { target: { value: yahoo.id } });
  fireEvent.click(button("Cancel"));
  expect(confirm).toHaveBeenCalledOnce();
  expect(onClose).toHaveBeenCalledOnce();
});
