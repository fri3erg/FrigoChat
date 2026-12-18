# Trusting a linked device from the phone

**Why:** the main PC (at home, running Claude) accepts `@claude` requests only from the phone and from itself, because
linking a device is how WhatsApp accounts are stolen. The user also writes from a laptop that runs its own FrigoChat;
those requests were refused with a warning. They want the laptop to work too, without opening the door to a thief's
device.

**Approved 2026-12-18:** trust a device from the phone.

1. FrigoChat keeps WhatsApp's device number of the user's own messages: origin `device:N` (N ≥ 1; the phone is
   device 0). Messages stored before keep `other`, which never counts.
2. A `@claude` request from a device not trusted is held, and the main PC asks once in the own chat: reply `trust`
   from the phone to let that device ask. While that question is open (15 minutes), other requests from unknown
   devices are refused without another question.
3. `trust` counts only when written on the phone or on the main PC itself, checked on the message as it arrived: a
   trusted device can never vouch for another one.
4. The device is then trusted for 30 days (WhatsApp may give its number to a device linked after it is removed), and
   the held request runs. After 30 days the question comes again.
5. A trusted device counts like the phone everywhere the assistant asks "is this the user": requests, answers, the
   context given to Claude, the to-do check and the source of a to-do.
6. The Assistant settings list the trusted devices, until when, and can forget one.

**Approaches considered:** a pairing code shown on the main PC and typed on the laptop (the code would travel through
WhatsApp, which a linked thief also reads); trusting every FrigoChat install that posts in the sync group (any linked
device can post there). Confirmation from the phone is the only proof a linked device can't give.

**Known limit:** what the user's laptop writes counts as the user, including anything Claude on that laptop writes in
the own chat. The laptop is the user's, so that is accepted.
