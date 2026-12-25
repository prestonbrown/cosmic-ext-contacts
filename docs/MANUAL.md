# Contacts manual

Contacts is an address book for the COSMIC desktop. It works with the contacts that Evolution Data Server (EDS) keeps:
those of your online accounts and those stored only on this computer.

This manual covers using it. For installing and building, see the [README](../README.md).

## Contents

- [Adding your accounts](#adding-your-accounts)
- [The window](#the-window)
- [Finding a contact](#finding-a-contact)
- [Using a card](#using-a-card)
- [Adding and editing](#adding-and-editing)
- [Pictures](#pictures)
- [Groups](#groups)
- [Deleting and undoing](#deleting-and-undoing)
- [When a save does not go through](#when-a-save-does-not-go-through)
- [Importing](#importing)
- [Exporting and copying](#exporting-and-copying)
- [Settings](#settings)
- [Keyboard reference](#keyboard-reference)
- [Command line](#command-line)
- [Troubleshooting](#troubleshooting)

## Adding your accounts

Choose **Accounts…** at the bottom of the sidebar or in the File menu. It opens the Online Accounts tool
(`gnome-online-accounts-gtk`). Add a Google, Nextcloud or other CardDAV account there and switch on its contacts. Its
address book then appears in the sidebar.

If the tool is not installed, Contacts shows the command that installs it.

## The window

The sidebar on the left lists **All contacts**, your address books and your groups, with the number of contacts in
each. Beside a book:

- a lock means it is read-only
- a warning sign means it needs you to sign in again, or could not be opened
- a network sign means it is offline

The list is in the middle and the card of the selected contact is on the right. Drag the lines between them to change
their widths; double-click a line to reset it.

In a narrow window there is one pane at a time, with a Back button on the card.

![A card in a narrow window](images/narrow.png)

## Finding a contact

Press Ctrl+F and type. The search looks at names, nicknames, companies, email and postal addresses, notes and phone
numbers. Phone numbers match by their digits, however they are written. If you are looking inside one book or group and nothing
matches, **Search all contacts** widens the search.

With the list focused, typing letters jumps to the name that starts with them. The letters beside the list jump to
that part of it.

## Using a card

![A contact card](images/card.png)

- Click an email address to write to it, a website to open it, or a postal address to see it on a map.
- A phone number opens in the app set to handle calls. Call and message buttons appear only when there is one.
- Hover over a field, or move to it with Tab, to get its copy button.
- **Saved in**, at the bottom, names the address book.

A number with an extension is dialed without it. A field that holds two numbers, or a link with hidden characters, can
be copied but not opened.

## Adding and editing

Press **New** (Ctrl+N) for a new contact, or **Edit** (Ctrl+E) to change the one shown. **Add** or **Save** (Ctrl+S)
saves. A new contact shows an empty phone and email; empty fields are not saved.

![Editing a contact](images/edit.png)

- **Person** or **Company** sets how the card is titled.
- **Add field** adds a phone, email, address, date, note and so on.
- A birthday or date needs both a month and a day. The year is optional.
- Choose a field's label from the menu above it, or write your own.
- The star marks the preferred phone or email. The trash button removes a field.

A new contact goes into the book you are looking at if it can take one, otherwise the one chosen under **Save in** in
Settings. The form
also lets you pick.

Changes are kept as a draft while you type, so they survive a crash. **Cancel** or Esc discards them at once, and a
message offers **Undo** (also Ctrl+Z) for 10 seconds. Choosing another contact keeps the draft, and **Undo** on that
message goes back to the form. Contacts with a draft are listed under **Unsaved changes** in the sidebar, and Ctrl+Shift+D continues one.

Contacts in a read-only book, mailing lists and Apple-style groups cannot be edited. Lines of a card that the form does
not show are kept as they are.

## Pictures

In the form, **Choose picture** (or **Change picture**) takes a PNG, JPEG, WebP or GIF file of up to 32 MiB. For a picture that is not square,
move the slider to pick the part to keep. The picture is saved at no more than 720 pixels a side. **Remove picture** takes it
off the card.

## Groups

A group is a name written on a contact. To put someone in a group, edit the contact, add the **Groups** field and type
the name. Separate several with commas; write `\,` for a comma inside a name. A group appears in the sidebar while at
least one contact has it.

## Deleting and undoing

Press Delete, or the **Delete** button on a card. The contact disappears and a message offers **Undo** for 10 seconds.
After that it is deleted from the address book. A server book has to be online for this.

If you quit before the 10 seconds are over, the contact is deleted right away, without a window. A server that does not
answer within a minute keeps the contact.

Ctrl+Z undoes a saved edit or a new contact, and Ctrl+Shift+Z redoes it. This covers the last 20 made while the app
has been open. It will not overwrite a change made to the contact since.

## When a save does not go through

Your edit is kept in all of these cases. A banner above the form says what happened.

| Banner | What you can do |
|---|---|
| Someone else changed this contact too | Pick **Mine** or **Theirs** for each field, then **Save** |
| This contact was deleted | **Save as new**, or **Discard** |
| Your change was replaced by a newer version | **Review** it |
| The change was refused or not saved, or the book does not allow changes | **Try again**, or **Copy to another account** |
| Contacts could not confirm the save | **Check again** |

![A contact deleted elsewhere while it was being edited](images/save-failed.png)

![Choosing between two versions](images/clash.png)

If a server book is offline, the change is saved on this computer and marked **Waiting to sync**. Contacts checks it
again when the book is back.

## Importing

Choose **File > Import…** (Ctrl+Shift+I) and pick a `.vcf` file.

![The import dialog](images/import.png)

The dialog says how many contacts the file holds and asks which address book they go into. A contact that is already
there, by its identifier, can be kept as it is or replaced with the file's version. Replacing removes details that only
the old card had. The old cards are first saved to a file, and the message names it. To get one back, import that file
and choose **Replace**.

A card without an identifier counts as new, so importing such a file twice adds its contacts twice.

A message says how many contacts were added, and where the old cards were saved. If some could not be saved, a dialog
stays up and names the first few. If the contacts in the file
have identifiers, import it again and choose **Keep what is there** to add only the missing ones.

If the address book cannot be reached, the import stops and says how many contacts went in. **Try again** goes on with
the rest.

Some servers refuse a contact whose identifier holds a colon or a comma. The contact is then saved there under a changed
identifier, and importing the same file again still finds it.

A card that is cut off, or has no name, company, phone, email or postal address, is not imported. The dialog counts these.

Links in a file that point at files on your computer are dropped. Files over 64 MiB or with more than 10,000 contacts
are refused. **Stop** ends a long import; contacts already added stay.

## Exporting and copying

- **File > Export…** (Ctrl+Shift+E) saves the selected contact as a `.vcf` file.
- **Edit > Copy as vCard** (Ctrl+Shift+C) puts it on the clipboard.

Both work for read-only books too.

## Settings

Open **View > Settings…** (Ctrl+comma).

- **Sort by** first or last name.
- **Show names as** "First Last" or "Last, First".
- **Save in**: the book for new contacts.
- **Open addresses in**: a maps app, OpenStreetMap in the browser, or automatic.

## Keyboard reference

**View > Keyboard shortcuts…** (Ctrl+?) shows this list in the app.

| Key | Does |
|---|---|
| Ctrl+N | New contact |
| Ctrl+E, or Enter on a card | Edit |
| Ctrl+S | Save |
| Delete | Delete the contact |
| Ctrl+Z, Ctrl+Shift+Z | Undo, redo |
| Ctrl+Shift+D | Continue unsaved changes |
| Ctrl+Shift+C | Copy as vCard |
| Ctrl+Shift+E | Export |
| Ctrl+Shift+I | Import |
| Ctrl+F | Search |
| Up, Down, Home, End | Previous, next, first, last contact |
| Page Up, Page Down | Scroll the card, while it is the active pane |
| F6 | Next pane |
| Tab, Shift+Tab | Next or previous control |
| F9 | Show or hide the sidebar |
| Esc | Close the top thing: a list, a dialog, a panel, the form; else clear the search or go back |
| Ctrl+comma | Settings |
| Ctrl+W, Ctrl+Q | Close the window, quit |

While the card is the active pane, the arrow keys and Home and End scroll it.

## Command line

```sh
cosmic-ext-contacts                        # open the window
cosmic-ext-contacts show BOOK-UID UID      # show one contact, in the open window if there is one
cosmic-ext-contacts --version
```

The identifiers are those of EDS.

## Troubleshooting

**"Contacts service isn't available".** Install the `evolution-data-server` package and press **Try again**.

**"… needs you to sign in again".** The account's sign-in ran out, or the system lost it. Press **Sign in…** and sign
in in Online Accounts.

![A Google account that needs a new sign-in](images/account-signed-out-light.png)

- The saved contacts stay visible, or are missing if none were saved.
- A change to one of the account's contacts cannot reach it. A save or delete can take a minute or two to fail.
- If a save fails, your edit is kept on this computer. Save it again after you sign in.
- In Online Accounts, pick the account, then **Sign In**. Your browser follows.
- For a Google account, Google asks for access for "GNOME". That is expected.
- **Close** hides the bar. **Sign in…** then shows under the account's first address book.

**A new account's contacts do not appear.** Check that contacts are switched on for the account in Online Accounts.

**There are no call or message buttons.** No installed app handles `tel:` or `sms:` links. You can still copy the
number.

**A book could not be opened.** Contacts tries again by itself; **Try again** does it at once.
