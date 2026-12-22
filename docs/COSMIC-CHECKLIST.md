# Checks for a real COSMIC session

Everything so far ran in a virtual desktop (headless sway) against a private EDS with made-up contacts. Run these in
a real COSMIC session, with a real account where one is named. Each line gives the expected result.

1. Launch "Contacts" from the app launcher: the window opens with the Contacts icon in the title bar, dock and
   launcher, in the current theme (dark and light).
2. Switch the COSMIC theme between dark and light while the window is open: it follows without a restart.
3. Start it with no account and no local contacts: "No contacts yet" with an Online Accounts button.
4. Press Online Accounts (with `gnome-online-accounts-gtk` installed): the accounts window opens. Without it, the
   button says to install the package.
5. Add a Google account with contacts switched on: its book appears in the sidebar, then its contacts fill the list.
6. Add a Nextcloud account the same way: its books appear, and a read-only one shows a lock.
7. Let an account's sign-in expire (or revoke it online): a banner names the account, with a button for Online
   Accounts, and the saved contacts stay visible.
8. Change a contact in another app (Evolution, or the account's website) while Contacts is open: the card and list
   update without a restart.
9. Click an email address: your mail app opens a new message to it.
10. Click a phone number with an app set for `tel:`: that app opens. With none set, there is a copy button and no call
    button.
11. Click a postal address with Automatic maps and no `geo:` handler: the browser opens OpenStreetMap at that address.
12. Click a website: the browser opens it.
13. Press the copy button of a field, then paste elsewhere: the value is pasted.
14. Scroll a long list with a mouse wheel and a touchpad at scale 100% and at 200%: smooth, no blank rows.
15. Type a name in the search field, then press Escape: the list is filtered, then complete again.
16. Type letters with the list focused: it jumps to the name that starts with them.
17. Press F9 and F6, Ctrl+comma, Ctrl+W and Ctrl+Q: the sidebar toggles, focus moves between panes, Settings opens,
    the window closes, the app quits.
18. Shrink the window below 648 px: one pane at a time, with a Back button on the card.
19. Start `cosmic-ext-contacts` a second time: the open window is raised, no second window appears.
20. Change the sort order in Settings: the list reorders at once, and the choice survives a restart.
21. With Contacts open, stop the `evolution-addressbook-factory` process (D-Bus starts it again on demand): the list keeps
    its contacts, and Contacts reconnects by itself.
22. Run `cosmic-ext-contacts --version`: prints `cosmic-ext-contacts 0.2.0`.
23. Open the idle window and watch `top` for a minute: CPU stays near zero.
