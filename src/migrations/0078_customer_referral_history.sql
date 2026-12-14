drop index referral_invitations_inviter;

create index referral_invitations_inviter_history
    on referral_invitations(inviter_id, created_at desc, invitee_id desc);

create index referral_rebates_inviter_history
    on referral_rebates(inviter_id, created_at desc, id desc);

create index referral_transfers_user_history
    on referral_transfers(user_id, created_at desc, id desc);
