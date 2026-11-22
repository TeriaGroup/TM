use std::borrow::Cow;
use tm_windows::details::{Group, Record, activity::DiskSource};

macro_rules! dimensions {
    ($r:ident; $($v:ident,$key:literal,$title:literal,$get:expr;)+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum Dimension {$($v,)+}
        impl Dimension {
            pub const ALL:&'static [Self]=&[$(Self::$v,)+];
            pub fn key(self)->&'static str {match self {$(Self::$v=>$key,)+}}
            pub fn title(self)->&'static str {match self {$(Self::$v=>$title,)+}}
            pub fn find(s:&str)->Option<Self>{match s {$($key=>Some(Self::$v),)+_=>None}}
            pub fn get(self,$r:&Record)->Option<Cow<'_,str>> { let value:Option<Cow<'_,str>>=match self {$(Self::$v=>$get,)+};value.filter(|s|!s.is_empty()) }
        }
    }
}
dimensions! {r;
    Image,"exe","Исполняемый файл",Some(r.name.as_str().into());
    Title,"title","Отображаемое имя",Some(r.display_name.as_str().into());
    Publisher,"publisher","Издатель",Some(r.publisher.as_str().into());
    User,"user","Учётная запись",Some(r.user.as_str().into());
    Domain,"domain","Домен пользователя",r.user.split_once('\\').map(|(d,_)|d.into());
    Account,"account","Имя без домена",r.user.rsplit('\\').next().map(Into::into);
    Folder,"folder","Каталог образа",r.path.as_deref().and_then(|s|std::path::Path::new(s).parent()).and_then(|p|p.to_str()).map(Into::into);
    Path,"path","Полный путь",r.path.as_deref().map(Into::into);
    Description,"description","Описание файла",Some(r.description.as_str().into());
    Session,"session","Сеанс",Some(r.session.to_string().into());
    Parent,"parent","Родительский PID",Some(r.parent.to_string().into());
    Class,"type","Тип процесса",Some(match r.group {Group::App=>"app",Group::Background=>"background",Group::Windows=>"windows"}.into());
    Arch,"arch","Архитектура",r.extra.category(0).map(Into::into);
    Priority,"priority","Класс приоритета",r.priority.map(crate::shell::priority_name).filter(|s|*s!="—").map(Into::into);
    Virtual,"uac","Виртуализация UAC",r.extra.category(21).map(Into::into);
    Engine,"engine","Движок GPU",r.graphics.gpu.engine.as_deref().map(Into::into);
    Source,"source","Источник счётчиков диска",Some(match r.activity.source {DiskSource::System=>"system",DiskSource::Etw=>"etw",DiskSource::Waiting=>"waiting",DiskSource::Unavailable=>"unavailable"}.into());
    Elevation,"elevated","Повышенные права",r.extra.category(1).map(Into::into);
}
