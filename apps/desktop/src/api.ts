// The app's commands, one function for each. Only this file imports
// @tauri-apps/api. The Rust side is src-tauri/src/commands.rs.
import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  ConnectionState,
  EnvelopeView,
  SendEntries,
  SendOutcome,
  SendView,
  SentPage,
} from "./server/types";

export interface AppInfo {
  version: string;
  platform: "linux" | "macos" | "windows";
  updates: "inPlace" | "notice" | "off";
}

export interface Settings {
  autoCheck: boolean;
}

export interface UpdateInfo {
  version: string;
  // Not signed, so it may only be shown as plain text.
  notes: string | null;
}

// What check_for_update and install_update throw.
export type UpdateError =
  | {
      kind:
        | "offline"
        | "badSignature"
        | "tooLarge"
        | "insecure"
        | "busy"
        | "installFailed"
        | "other";
    }
  // The old app is at this path now.
  | { kind: "appMoved"; path: string };

export type UpdateState =
  | { state: "idle" }
  | { state: "checking" }
  | ({ state: "available" } & UpdateInfo)
  // null if the size isn't known.
  | { state: "downloading"; percent: number | null }
  | { state: "installing" }
  | { state: "failed"; error: UpdateError }
  | { state: "unfinished" };

// In points of 1/72 inch from the top left corner of the page as it is shown.
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PageSize {
  width: number;
  height: number;
  // 0, 90, 180 or 270 degrees clockwise. The width and the height include it.
  rotation: number;
}

// A field at one of its places. All places of one group have one value.
export type DocumentField = {
  group: string;
  // Starts at 1.
  page: number;
  bounds: Rect;
  readOnly: boolean;
  required: boolean;
  // The value is still that of the file, but it can't be drawn, or it can mean several
  // options of a list. It must be changed or cleared.
  unusable: boolean;
} & (
  | { kind: "text"; multiline: boolean; maxLength: number | null }
  | { kind: "checkBox"; onState: string }
  | { kind: "radio"; onState: string }
  | {
      kind: "choice";
      options: { export: string; display: string }[];
      combo: boolean;
      multiSelect: boolean;
    }
  | { kind: "signature" }
);

export type FieldValue =
  | { kind: "text"; value: string }
  // The onState of the buttons that are on, for check boxes and radio buttons.
  | { kind: "button"; value: string | null }
  // The export value of an option. "" is one without a text, which counts as no choice.
  | { kind: "choice"; value: string | null }
  // Whether the signature is drawn there.
  | { kind: "signature"; value: boolean };

// An item that the user placed.
export interface Placed {
  // Starts at 1.
  page: number;
  rect: Rect;
  kind: { text: { value: string; multiline: boolean } } | "check" | "signature" | "initials";
}

export interface Values {
  // By group. Every group must be there.
  fields: Record<string, FieldValue>;
  placed: Placed[];
}

export interface DocumentView {
  // Another number for each document that is opened.
  id: number;
  // Without its folder.
  name: string;
  pages: PageSize[];
  fields: DocumentField[];
  values: Values;
  // Whether a copy would have more than the last one.
  unsaved: boolean;
  // Whether there are entries for sending that weren't sent.
  unsavedEntries: boolean;
  hasSignature: boolean;
  hasInitials: boolean;
}

// What open_document, open_dropped, page_image, set_values, set_signature, new_template
// and open_template throw.
export interface DocumentError {
  kind:
    | "password"
    | "signed"
    | "damaged"
    | "tooLarge"
    | "tooComplex"
    | "layers"
    | "cannotDraw"
    | "unreadable"
    | "crashed"
    | "noDocument"
    | "refused"
    // An update is replacing the app, which then starts again.
    | "updating";
}

// What save_copy throws.
export type SaveError =
  | {
      kind:
        | "noDocument"
        // An update is replacing the app, which then starts again.
        | "updating"
        // A copy is being written already.
        | "saving"
        // The app refused the last values, or they came during an update. So the
        // copy would lack them.
        | "refused"
        | "tooLarge"
        | "tooComplex"
        | "crashed"
        // The user chose the original, or a file that is being opened. Neither is replaced.
        | "isOriginal"
        // The user chose a file in which the app keeps the seal key.
        | "isKeyFile"
        | "unwritable"
        // The copy couldn't be sealed, or a check found that more than the seal
        // changed.
        | "badSeal";
    }
  // The seal key can't be used. "io" is not about the passphrase, which was right or
  // not reached: the key's files can't be read or written.
  | { kind: "sealKey"; error: KeyError }
  // It is used, but there is none: never made, or the last one was refused or
  // came during an update.
  | { kind: "noImage"; which: "signature" | "initials" }
  // This can't be drawn: the group of a field, or an index in `Values.placed`.
  | { kind: "unusable"; field: string }
  | { kind: "unusable"; placed: number };

export type SaveOutcome = "saved" | "cancelled";

// The personal seal key, as its certificate says.
export interface SealKeyInfo {
  subject: string;
  issuer: string;
  // As in "2027-01-15T08:00:00Z".
  notAfter: string;
  // Nobody else vouches for the name.
  selfSigned: boolean;
}

// What the five commands for the seal key throw, and save_copy as part of its own.
export interface KeyError {
  kind:
    | "noKey"
    // Also a PKCS#12 file that is damaged, or protected in a way that the app can't
    // read: it can't tell these apart.
    | "wrongPassphrase"
    // Fewer than 10 characters.
    | "tooShort"
    // It has a control character, or one that a key file can't take, such as an
    // emoji.
    | "badPassphrase"
    | "badName"
    | "badEmail"
    | "expired"
    | "notYetValid"
    | "rsaNotSupported"
    | "unusable"
    // Only from save_copy: what seal_key said before wasn't about this key, or it couldn't
    // read the certificate. It is right now, so the user has to agree again.
    | "otherCertificate"
    // The user chose the file in which the app itself keeps the key.
    | "isOwnFile"
    // The user chose the file of what is open or being opened.
    | "isOriginal"
    | "io";
}

export type KeyOutcome = "done" | "cancelled" | "noKey";

export type OpenOutcome =
  | "opened"
  | "cancelled"
  | "unsaved"
  // Only from openDropped: the token is of no file any more.
  | "gone"
  // The file isn't a template that the format allows. What was open stays.
  | ({ kind: "problems" } & ProblemList);

// Where a problem of a template is: at a JSON pointer, at the variable with this ID, or
// at no place that is known.
export type Place = { pointer: string } | { variable: string } | "none";

export interface Problem {
  place: Place;
  code: "invalid" | "unknown" | "duplicate" | "limit" | "reference" | "newer" | "missing";
  // Can quote the file, so it may only be shown as plain text.
  text: string;
}

export interface ProblemList {
  // At most 100.
  first: Problem[];
  // How many there are besides.
  more: number;
}

// One of the agreements that come with the app.
export interface Starter {
  // For newTemplate.
  name: string;
  title: string;
  // What the user should know before using it.
  notice: string;
}

export interface TemplateView {
  // Another number for each answer. What is sent with an older one doesn't count.
  id: number;
  // The file's, without its folder. The title, if there is no file yet.
  name: string;
  // The template as JSON.
  content: string;
  // The highest number of a change that the app knows. The next change gets the one
  // above.
  change: number;
  unsaved: boolean;
  // Changes were lost when the page was loaded again.
  missing: boolean;
}

// "noTemplate" means that no template is open, or that the number was an older one.
export type TemplateChanged = { kind: "known"; unsaved: boolean } | { kind: "noTemplate" };

// What template_changed, preview_template, preview_page and save_template throw. The first
// only throws "updating".
export interface TemplateError {
  kind:
    // An update is replacing the app, which then starts again. The change counts as unsaved.
    | "updating"
    // The template is being saved already.
    | "saving"
    | "tooLarge"
    | "crashed"
    // The user chose a file in which the app keeps something of its own.
    | "ownFile"
    | "cantWrite"
    // The page sent values that aren't allowed, or asked for a page that isn't there.
    | "refused";
}

// Why a template can't be drawn: the signing spot with this ID is too wide for its place,
// no font has this character, something doesn't fit, there are too many pages, or the PDF
// couldn't be written.
export type Undrawable = { spot: string } | { character: string } | "no_room" | "pages" | "writer";

export type TemplatePreview =
  | {
      kind: "drawn";
      // The draft's number, for previewPage.
      preview: number;
      pages: PageSize[];
      // Those of single values, which aren't in the draft.
      values: ProblemList;
    }
  // The format doesn't allow the content, or there is no draft with these values.
  | ({ kind: "problems" } & ProblemList)
  | { kind: "undrawable"; reason: Undrawable }
  // A newer preview or a save took its place, or the template was closed or loaded again.
  // Two calls with the same `change` can overtake each other. So if this answers the page's
  // last call and no save ended it, the page asks again.
  | { kind: "superseded" }
  // As in TemplateChanged.
  | { kind: "noTemplate" };

export type TemplateSaved =
  | {
      kind: "saved";
      // The file's, without its folder.
      name: string;
      // The user went on working while the template was saved.
      unsaved: boolean;
      // Whether the name ends in ".json". Any other file can only be opened as a template
      // by openTemplate, and not by dropping it.
      isJson: boolean;
    }
  | { kind: "cancelled" }
  // Another program changed or removed the file. Nothing was written.
  | { kind: "changed" }
  | { kind: "gone" }
  // The file is marked so that nobody writes to it. Nothing was written.
  | { kind: "readOnly" }
  // The format doesn't allow the content. Nothing was written.
  | ({ kind: "problems" } & ProblemList)
  // As in TemplateChanged.
  | { kind: "noTemplate" };

export type CloseOutcome = "closed" | "unsaved" | "saving";

export type Notice =
  // The user wants to end the app, and there is unsaved work or a copy is being saved.
  | { kind: "closeAsked" }
  // A file came from the file manager, from a second start of the app, or was dropped
  // on the window. The page calls openDropped with the token.
  | { kind: "arrived"; token: string };

export function pageReady(): Promise<void> {
  return invoke("page_ready");
}

function pageError(text: string): Promise<void> {
  return invoke("page_error", { text });
}

export function appInfo(): Promise<AppInfo> {
  return invoke("app_info");
}

export function getSettings(): Promise<Settings> {
  return invoke("get_settings");
}

export function setAutoCheck(enabled: boolean): Promise<void> {
  return invoke("set_auto_check", { enabled });
}

export function checkForUpdate(): Promise<UpdateInfo | null> {
  return invoke("check_for_update");
}

export function getUpdateState(): Promise<UpdateState> {
  return invoke("get_update_state");
}

// Installs the update that was shown last, if it is `version`, the one the user
// agreed to; the app refuses any other. The app restarts when it is done.
export function installUpdate(version: string): Promise<void> {
  return invoke("install_update", { version });
}

export function openDownloadPage(): Promise<void> {
  return invoke("open_download_page");
}

// The licence texts of everything in the app. null means a build without the
// file: only a package has it.
export function licences(): Promise<string | null> {
  return invoke("licences");
}

// Shows the system's dialog. "unsaved" means that there is unsaved work, which
// closeDocument(true) gives up.
export function openDocument(): Promise<OpenOutcome> {
  return invoke("open_document");
}

// Opens the file of the notice "arrived", as a template if its name ends in ".json". On "unsaved", the page asks the user. The
// token still works then: after closeDocument(true), the page calls this again. The
// same goes for the error "updating", once the update has failed. After any other answer
// the token is used up. "gone" means that it was before, or that too many files came
// after this one: there is nothing to open, and nothing to ask.
export function openDropped(token: string): Promise<OpenOutcome> {
  return invoke("open_dropped", { token });
}

// null if no document is open.
export function getDocument(): Promise<DocumentView | null> {
  return invoke("document");
}

// A PNG of a page, this many pixels wide. Pages start at 1. `document` is the id
// of the view that the page belongs to.
export function pageImage(document: number, page: number, width: number): Promise<ArrayBuffer> {
  return invoke("page_image", { document, page, width });
}

// `document` is the id of the view that the values belong to. Values that are
// refused aren't kept, and the document counts as unsaved. The same goes for other
// values than before that come during an update ("updating").
export function setValues(document: number, values: Values): Promise<void> {
  return invoke("set_values", { document, values });
}

// The app keeps the image until it ends. At most 4 MiB. One that is refused isn't
// kept, and neither is the one before. The same goes for another image than before
// that comes during an update ("updating").
export function setSignature(which: "signature" | "initials", png: Uint8Array): Promise<void> {
  return invoke("set_signature", { which, png: Array.from(png) });
}

// Builds a copy and shows the system's dialog. `document` is the id of the view.
// Only called once the last setValues and setSignature have answered: the copy has
// what the app has.
// What the user does meanwhile isn't in the copy, and stays unsaved.
// With `seal`, the copy is sealed with the seal key, and `passphrase` is that of the
// key: null is a wrong one. Without `seal`, it isn't used.
export function saveCopy(
  document: number,
  seal: boolean,
  passphrase: string | null,
): Promise<SaveOutcome> {
  return invoke("save_copy", { document, seal, passphrase });
}

// null if there is no seal key. It throws "unusable" if there is one that the app
// can't describe, which can still be replaced or deleted.
export function sealKey(): Promise<SealKeyInfo | null> {
  return invoke("seal_key");
}

// Makes a seal key with a certificate of its own. It replaces the one before.
export function makeSealKey(name: string, email: string | null, passphrase: string): Promise<void> {
  return invoke("make_seal_key", { name, email, passphrase });
}

// Shows the system's dialog. The key replaces the one before. `filePassword` is
// that of the file, which a PEM file doesn't need, and `passphrase` the new one.
export function importSealKey(filePassword: string, passphrase: string): Promise<KeyOutcome> {
  return invoke("import_seal_key", { filePassword, passphrase });
}

// Shows the system's dialog. The file has the passphrase of the seal key.
export function exportSealKey(): Promise<KeyOutcome> {
  return invoke("export_seal_key");
}

// Doesn't ask first.
export function deleteSealKey(): Promise<KeyOutcome> {
  return invoke("delete_seal_key");
}

// Without `force`, unsaved work stays. After "closeAsked", the app also ends if this
// answers "closed". It forgets that the user wanted that as soon as it accepts values,
// opens a document or a template, hears by templateChanged that the user goes on, or
// answers "unsaved" or "saving" to a call without `force`.
export function closeDocument(force: boolean): Promise<CloseOutcome> {
  return invoke("close_document", { force });
}

// Opens an empty template, or the starter agreement with this name. It has no file yet.
// "unsaved" as for openDocument: there is unsaved work, whatever is open.
export function newTemplate(starter: string | null): Promise<OpenOutcome> {
  return invoke("new_template", { starter });
}

export function starters(): Promise<Starter[]> {
  return invoke("starters");
}

// Shows the system's dialog, and opens the file as a template.
export function openTemplate(): Promise<OpenOutcome> {
  return invoke("open_template");
}

// null if no template is open. Only called when the page is loaded and after an opening,
// since the numbers of the answers before are refused from then on.
export function getTemplate(): Promise<TemplateView | null> {
  return invoke("template");
}

// Tells the app the number of the page's last change. `template` is the id of the view.
// `goesOn` says that the user went on working, and so doesn't want to end the app after
// all. Without it, this only asks whether anything is unsaved.
export function templateChanged(
  template: number,
  change: number,
  goesOn: boolean,
): Promise<TemplateChanged> {
  return invoke("template_changed", { template, change, goesOn });
}

// Draws a draft of the template with these values, by the IDs of the variables: at most
// 10,000 characters each, and 1 MiB of UTF-8 together with their IDs. `complete` says whether every change up to the
// number `change` is in the content, which the app keeps whatever becomes of the preview.
export function previewTemplate(
  template: number,
  change: number,
  complete: boolean,
  content: string,
  values: ReadonlyMap<string, string>,
): Promise<TemplatePreview> {
  return invoke("preview_template", { template, change, complete, content, values });
}

// A page of the draft as a PNG, `width` pixels wide. Empty if there is another draft by now.
export function previewPage(preview: number, page: number, width: number): Promise<ArrayBuffer> {
  return invoke("preview_page", { preview, page, width });
}

// Saves the template. `content` is the template as JSON, with every change up to the number
// `change`. The system's dialog asks for a place if there is no file yet, or if the user
// wants it `elsewhere`. `replace` is the user's answer to "changed" or "gone".
export function saveTemplate(
  template: number,
  change: number,
  content: string,
  elsewhere: boolean,
  replace: boolean,
): Promise<TemplateSaved> {
  return invoke("save_template", { template, change, content, elsewhere, replace });
}

// As closeDocument, for a template.
export function closeTemplate(force: boolean): Promise<CloseOutcome> {
  return invoke("close_template", { force });
}

// Called once, when the page can show notices. What the app had to say before is
// sent then.
export function watch(onNotice: (notice: Notice) => void): Promise<void> {
  return invoke("watch", { channel: new Channel<Notice>(onNotice) });
}

// The error of a command as one of its kinds, which the app has logged. Undefined for
// anything else, which is a bug. Only the name of the command is logged then, because
// the error itself could quote something of the document.
export function knownError<E extends { kind: string }>(
  error: unknown,
  command: string,
): E | undefined {
  if (typeof error === "object" && error !== null && "kind" in error) return error as E;
  void report(`${command} failed without a known error`);
  return undefined;
}

// Writes to the app's log what kind of error there was, and where in the code. Never its
// text, which could quote something of a document. `where` is a name from the code, for an
// error that doesn't say its place.
export function reportError(error: unknown, where: string): Promise<void> {
  return send(() => {
    if (!(error instanceof Error)) return `unknown at ${where}`;
    return `${error.constructor.name} at ${placeOf(error) ?? where}`;
  });
}

// Only for a text from the code or a name that the web view has, never for what an error says.
export function report(text: string): Promise<void> {
  return send(() => text);
}

// Never fails: an error in here would be reported too, and so on without end.
async function send(text: () => string): Promise<void> {
  try {
    await pageError(text());
  } catch {
    // There is nowhere else to report it.
  }
}

// The first place in the app's bundle, as a file name without its folder.
function placeOf({ name, message, stack = "" }: Error): string | undefined {
  let frames = stack;
  // On Windows, the stack begins with the name and the message, which could look like a
  // place. If one of them was changed since, nobody knows where the frames begin. One
  // case can't be told apart: a message that was cut right before a line that looks like
  // a frame itself. No code of the page changes a message.
  if (stack.startsWith(`${name}:`) || /^ {4}at /m.test(stack)) {
    const head = message ? `${name}: ${message}\n` : `${name}\n`;
    if (!stack.startsWith(`${head}    at `)) return undefined;
    frames = stack.slice(head.length);
  }
  return frames.match(/\/assets\/([\w-]+\.js:\d+:\d+)/)?.[1];
}

// ------------------------------------------------------------------ the server

// All of these throw a ServerError.

export const connection = () => invoke<ConnectionState>("connection");
// Ends when the person has logged in in the browser, or with an error.
export const connectServer = (server: string, key: string) =>
  invoke<ConnectionState>("connect", { server, key });
export const chooseAccount = (id: string) => invoke<ConnectionState>("choose_account", { id });
export const cancelConnect = () => invoke<void>("cancel_connect");
export const disconnect = (forgetSent: boolean) =>
  invoke<ConnectionState>("disconnect", { forgetSent });
export const openConsole = () => invoke<void>("open_console");

export const sendEntries = (document: number) => invoke<SendView>("send_entries", { document });
export const setSendEntries = (document: number, revision: number, entries: SendEntries) =>
  invoke<void>("set_send_entries", { document, revision, entries });
export const discardSendEntries = (document: number) =>
  invoke<void>("discard_send_entries", { document });
// Throws if nothing was sent for sure, or `cancelled`.
export const sendDocument = (document: number, revision: number, anyway: boolean) =>
  invoke<SendOutcome>("send_document", { document, revision, anyway });
export const cancelSend = () => invoke<void>("cancel_send");
export const checkSend = (id: string) => invoke<SendOutcome>("check_send", { id });
export const sendDraft = (id: string) => invoke<SendOutcome>("send_draft", { id });

export const sentPage = (start: number) => invoke<SentPage>("sent", { start });
export const newSentList = () => invoke<void>("new_sent_list");
export const envelope = (id: string) => invoke<EnvelopeView>("envelope", { id });
// False if the person cancelled it.
export const download = (id: string) => invoke<boolean>("download", { id });
export const cancelDownload = () => invoke<void>("cancel_download");
